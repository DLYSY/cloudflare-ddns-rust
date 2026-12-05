use crate::initialize::load_conf::{Config, DnsRecord, IpResponseFormat, RecordType};
use futures_util::stream::{FuturesUnordered, StreamExt};
use log::{debug, info, warn};
use reqwest::{Client, Response, StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use std::collections::VecDeque;
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use tokio::time::Instant;
use url::Url;

const PROBE_LIMIT: usize = 4 * 1024;
const API_LIMIT: usize = 2 * 1024 * 1024;
const CLOUDFLARE_API: &str = "https://api.cloudflare.com/client/v4/";
const MAX_BATCH_SPLITS_PER_ROUND: usize = 8;

pub struct Updater<'a> {
    config: &'a Config,
    client: Client,
    api_base: Url,
    // Sorted once, so consecutive dirty records can be batched without building a map each round.
    order: Vec<usize>,
    confirmed: Vec<Option<IpAddr>>,
    retry_at: Option<Instant>,
    has_v4: bool,
    has_v6: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    index: usize,
    ip: IpAddr,
}

impl<'a> Updater<'a> {
    pub fn new(config: &'a Config) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .gzip(true)
            .pool_max_idle_per_host(1)
            .pool_idle_timeout(Duration::from_secs(180))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self::with_client(
            config,
            client,
            Url::parse(CLOUDFLARE_API).unwrap(),
        ))
    }

    fn with_client(config: &'a Config, client: Client, api_base: Url) -> Self {
        let records = &config.records;
        let mut order: Vec<_> = (0..records.len()).collect();
        order
            .sort_unstable_by(|&a, &b| group(&records[a]).cmp(&group(&records[b])).then(a.cmp(&b)));
        Self {
            config,
            client,
            api_base,
            order,
            confirmed: vec![None; records.len()],
            retry_at: None,
            has_v4: records.iter().any(|r| r.record_type == RecordType::A),
            has_v6: records.iter().any(|r| r.record_type == RecordType::AAAA),
        }
    }

    pub async fn tick(&mut self) -> Result<(), &'static str> {
        let mut failed = false;
        let (v4, v6) = tokio::join!(
            self.probe(self.has_v4, RecordType::A, &self.config.ipv4_url),
            self.probe(self.has_v6, RecordType::AAAA, &self.config.ipv6_url),
        );
        let mut logged_ip =
            |kind: RecordType, value: Result<Option<IpAddr>, &'static str>| match value {
                Ok(ip) => ip,
                Err(e) => {
                    warn!("IPv{} 探测失败: {e}", kind.as_u8());
                    failed = true;
                    None
                }
            };
        let v4 = logged_ip(RecordType::A, v4);
        let v6 = logged_ip(RecordType::AAAA, v6);
        let writes_ok = self.apply(v4, v6).await;
        if failed || !writes_ok {
            Err("部分 DNS 记录未能完成更新")
        } else {
            Ok(())
        }
    }

    async fn probe(
        &self,
        enabled: bool,
        kind: RecordType,
        url: &Url,
    ) -> Result<Option<IpAddr>, &'static str> {
        if !enabled {
            return Ok(None);
        }
        let response = self
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| "请求失败或超时")?;
        if !response.status().is_success() {
            return Err("HTTP 状态异常");
        }
        let bytes = read_limited(response, PROBE_LIMIT).await?;
        parse_ip(&bytes, kind, self.config.ip_response_format)
            .map(Some)
            .ok_or("响应没有唯一、有效的 IP")
    }

    async fn apply(&mut self, v4: Option<IpAddr>, v6: Option<IpAddr>) -> bool {
        let records = &self.config.records;
        let current = |i: usize| match records[i].record_type {
            RecordType::A => v4,
            RecordType::AAAA => v6,
        };
        if self.retry_at.is_some_and(|t| t > Instant::now()) {
            debug!("Cloudflare 写入处于退避期");
            return false;
        }
        self.retry_at = None;
        let mut ordered = self.order.iter().copied().peekable();
        let mut next_batch = |confirmed: &[Option<IpAddr>]| {
            let first = ordered.find_map(|i| {
                current(i)
                    .filter(|ip| Some(*ip) != confirmed[i])
                    .map(|ip| Change { index: i, ip })
            })?;
            let mut batch = vec![first];
            while batch.len() < self.config.batch_size {
                let Some(&i) = ordered.peek() else { break };
                if group(&records[first.index]) != group(&records[i]) {
                    break;
                }
                ordered.next();
                if let Some(ip) = current(i).filter(|ip| Some(*ip) != confirmed[i]) {
                    batch.push(Change { index: i, ip });
                }
            }
            Some(batch)
        };

        let mut in_flight = FuturesUnordered::new();
        let mut split_queue = VecDeque::new();
        let mut split_budget = MAX_BATCH_SPLITS_PER_ROUND;
        let mut updated = 0;
        let mut ok = true;
        loop {
            while self.retry_at.is_none() && in_flight.len() < self.config.max_in_flight {
                let Some(batch) = split_queue
                    .pop_front()
                    .or_else(|| next_batch(&self.confirmed))
                else {
                    break;
                };
                // A request can reach Cloudflare even if its response never arrives. Don't keep an
                // older confirmation that could suppress a necessary write if the IP reverts.
                for change in &batch {
                    self.confirmed[change.index] = None;
                }
                in_flight.push(write_batch(&self.client, &self.api_base, records, batch));
            }
            let Some((mut batch, outcome)) = in_flight.next().await else {
                break;
            };
            match outcome {
                Outcome::Confirmed => {
                    updated += batch.len();
                    for change in batch {
                        self.confirmed[change.index] = Some(change.ip);
                    }
                }
                Outcome::Rejected
                    if batch.len() > 1 && split_budget > 0 && self.retry_at.is_none() =>
                {
                    // A validation rejection rolls back the whole transaction. Isolate bad records,
                    // but cap the extra traffic in case several batches were misconfigured.
                    split_budget -= 1;
                    let second = batch.split_off(batch.len() / 2);
                    split_queue.push_back(batch);
                    split_queue.push_back(second);
                }
                Outcome::RateLimited(delay) => {
                    warn!("Cloudflare 写入限流，至少等待 {} 秒", delay.as_secs());
                    let deadline = Instant::now() + delay;
                    self.retry_at = Some(self.retry_at.map_or(deadline, |old| old.max(deadline)));
                    ok = false;
                }
                Outcome::Rejected | Outcome::Failed => {
                    let record = &records[batch[0].index];
                    warn!(
                        "Cloudflare 未确认 {} 条记录（首条: {}）",
                        batch.len(),
                        record.name
                    );
                    ok = false;
                }
            }
        }
        if updated > 0 {
            info!("Cloudflare 已确认更新 {updated} 条记录");
        }
        ok
    }
}

fn group(record: &DnsRecord) -> (&str, &str) {
    (&record.zone_id, &record.api_token)
}

fn parse_ip(bytes: &[u8], kind: RecordType, format: IpResponseFormat) -> Option<IpAddr> {
    fn parse(text: &str, kind: RecordType) -> Option<IpAddr> {
        let ip = match kind {
            RecordType::A => IpAddr::V4(text.parse().ok()?),
            RecordType::AAAA => IpAddr::V6(text.parse().ok()?),
        };
        (!ip.is_unspecified()).then_some(ip)
    }
    match format {
        IpResponseFormat::Plain => parse(std::str::from_utf8(bytes).ok()?.trim(), kind),
        IpResponseFormat::Json => {
            #[derive(Deserialize)]
            struct Probe<'a> {
                ip: &'a str,
            }
            parse(
                serde_json::from_slice::<Probe<'_>>(bytes).ok()?.ip.trim(),
                kind,
            )
        }
        IpResponseFormat::Text => {
            let mut ips = std::str::from_utf8(bytes)
                .ok()?
                .split(|c: char| !c.is_ascii_hexdigit() && !matches!(c, '.' | ':'))
                .filter_map(|s| parse(s, kind));
            let ip = ips.next()?;
            ips.all(|other| other == ip).then_some(ip)
        }
    }
}

async fn read_limited(mut response: Response, limit: usize) -> Result<Vec<u8>, &'static str> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err("响应超过长度限制");
    }
    let mut bytes = Vec::with_capacity(response.content_length().unwrap_or(0) as usize);
    while let Some(chunk) = response.chunk().await.map_err(|_| "无法读取响应")? {
        if chunk.len() > limit - bytes.len() {
            return Err("响应超过长度限制");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Serialize)]
struct Patch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    ttl: u32,
    proxied: bool,
    #[serde(serialize_with = "serialize_ip")]
    content: IpAddr,
}

fn serialize_ip<S: serde::Serializer>(ip: &IpAddr, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(ip)
}

impl<'a> Patch<'a> {
    fn new(record: &'a DnsRecord, ip: IpAddr, batch: bool) -> Self {
        Self {
            id: batch.then_some(&record.dns_id),
            kind: if ip.is_ipv4() { "A" } else { "AAAA" },
            name: &record.name,
            ttl: record.ttl,
            proxied: record.proxied,
            content: ip,
        }
    }
}

struct Patches<'a> {
    records: &'a [DnsRecord],
    changes: &'a [Change],
}

impl Serialize for Patches<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.changes.len()))?;
        for change in self.changes {
            seq.serialize_element(&Patch::new(&self.records[change.index], change.ip, true))?;
        }
        seq.end()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Confirmed,
    Rejected,
    Failed,
    RateLimited(Duration),
}

async fn write_batch(
    client: &Client,
    api_base: &Url,
    records: &[DnsRecord],
    changes: Vec<Change>,
) -> (Vec<Change>, Outcome) {
    let first = &records[changes[0].index];
    let mut url = api_base.clone();
    let is_batch = changes.len() > 1;
    url.path_segments_mut()
        .expect("HTTP API base URL")
        .pop_if_empty()
        .extend([
            "zones",
            &first.zone_id,
            "dns_records",
            if is_batch { "batch" } else { &first.dns_id },
        ]);
    let request = if is_batch {
        #[derive(Serialize)]
        struct Batch<'a> {
            patches: Patches<'a>,
        }
        client.post(url).json(&Batch {
            patches: Patches {
                records,
                changes: &changes,
            },
        })
    } else {
        client
            .patch(url)
            .json(&Patch::new(first, changes[0].ip, false))
    };
    let outcome = match request.bearer_auth(&first.api_token).send().await {
        Ok(response) => write_outcome(response).await,
        Err(e) => {
            debug!("Cloudflare 请求失败（超时: {}）", e.is_timeout());
            Outcome::Failed
        }
    };
    (changes, outcome)
}

async fn write_outcome(response: Response) -> Outcome {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        let delay = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_delay);
        return Outcome::RateLimited(delay.unwrap_or(Duration::from_secs(60)));
    }
    if !status.is_success()
        && !matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        )
    {
        warn!("Cloudflare 返回 HTTP {status}");
        return Outcome::Failed;
    }
    #[derive(Deserialize)]
    struct Envelope {
        success: bool,
    }
    let result = read_limited(response, API_LIMIT)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Envelope>(&bytes).ok());
    match result {
        Some(Envelope { success: true }) if status.is_success() => Outcome::Confirmed,
        Some(Envelope { success: false }) if !status.is_success() => Outcome::Rejected,
        _ => Outcome::Failed,
    }
}

fn retry_delay(value: &str) -> Option<Duration> {
    let duration = if let Ok(seconds) = value.parse::<u64>() {
        Duration::from_secs(seconds)
    } else {
        httpdate::parse_http_date(value)
            .ok()?
            .duration_since(SystemTime::now())
            .unwrap_or_default()
    };
    // Bound untrusted header values before adding them to an Instant.
    Some(duration.clamp(Duration::from_secs(1), Duration::from_secs(86_400)))
}

#[cfg(test)]
mod tests;
