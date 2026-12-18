use crate::initialize::load_conf::{Config, DnsRecord, IpResponseFormat, RecordType};
use bytes::{Bytes, BytesMut};
use futures_util::stream::{FuturesUnordered, StreamExt};
use log::{debug, info, warn};
use reqwest::{Client, Response, StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize, Serializer};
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
    // 配置已按区域和凭据分组时，直接按原顺序遍历，不分配索引表。
    order: Option<Vec<usize>>,
    enabled: [bool; 2],
    // 同一地址族共用一个目标 IP。每条记录只需一字节：None 待写，Some(()) 已确认。
    target: [Option<IpAddr>; 2],
    confirmed: Vec<Option<()>>,
    synced: bool,
    retry_at: Option<Instant>,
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
        let order = (!records.is_sorted_by_key(group)).then(|| {
            let mut indices: Vec<_> = (0..records.len()).collect();
            indices.sort_unstable_by_key(|&i| (group(&records[i]), i));
            indices
        });
        let mut enabled = [false; 2];
        for record in records {
            enabled[record.record_type as usize] = true;
        }
        Self {
            config,
            client,
            api_base,
            order,
            enabled,
            target: [None; 2],
            confirmed: vec![None; records.len()],
            synced: false,
            retry_at: None,
        }
    }

    pub async fn tick(&mut self) -> Result<(), &'static str> {
        // 限流期间不发写请求，也不做本轮用不上的公网 IP 探测。
        if self.retry_at.is_some_and(|t| t > Instant::now()) {
            return Err("Cloudflare 写入处于退避期");
        }
        self.retry_at = None;
        let (v4, v6) = tokio::join!(
            self.probe(RecordType::A, &self.config.ipv4_url),
            self.probe(RecordType::AAAA, &self.config.ipv6_url),
        );
        let current = [v4, v6];
        // 仍然每轮探测；只有上次全部确认且地址未变时，才能跳过记录扫描。
        if self.synced && current == self.target {
            return Ok(());
        }
        self.synced = false;
        let available = current.map(|ip| ip.is_some());
        if available != [false; 2] {
            let changed = [
                v4.is_some() && v4 != self.target[0],
                v6.is_some() && v6 != self.target[1],
            ];
            if changed == self.enabled {
                self.confirmed.fill(None);
            } else if changed != [false; 2] {
                // 一个地址族探测失败时保留其历史状态，另一个仍可独立更新。
                for (record, flag) in self.config.records.iter().zip(&mut self.confirmed) {
                    if changed[record.record_type as usize] {
                        *flag = None;
                    }
                }
            }
            self.target = [v4.or(self.target[0]), v6.or(self.target[1])];
            self.synced = self.apply(current).await && available == self.enabled;
        }
        self.synced.then_some(()).ok_or("部分 DNS 记录未能完成更新")
    }

    async fn probe(&self, kind: RecordType, url: &Url) -> Option<IpAddr> {
        if !self.enabled[kind as usize] {
            return None;
        }
        self.fetch_ip(kind, url)
            .await
            .map_err(|e| warn!("{kind:?} 记录地址探测失败: {e}"))
            .ok()
    }

    async fn fetch_ip(&self, kind: RecordType, url: &Url) -> Result<IpAddr, &'static str> {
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
        parse_ip(&bytes, kind, self.config.ip_response_format).ok_or("响应没有唯一、有效的 IP")
    }

    async fn apply(&mut self, current: [Option<IpAddr>; 2]) -> bool {
        let records = &self.config.records;
        // 每轮最多格式化两次地址，批次只传索引，不复制 IP、域名和凭据。
        let addresses = current.map(|ip| ip.map(|ip| ip.to_string()));
        let mut ordered = (0..records.len())
            .map(|i| self.order.as_ref().map_or(i, |order| order[i]))
            .peekable();
        let mut next_batch = |confirmed: &[Option<()>]| {
            let dirty = |i: usize| {
                confirmed[i].is_none() && current[records[i].record_type as usize].is_some()
            };
            let first = ordered.find(|&i| dirty(i))?;
            let mut batch = Vec::with_capacity(self.config.batch_size.min(ordered.len() + 1));
            batch.push(first);
            while batch.len() < self.config.batch_size {
                let Some(i) = ordered.next_if(|&i| group(&records[first]) == group(&records[i]))
                else {
                    break;
                };
                if dirty(i) {
                    batch.push(i);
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
                in_flight.push(write_batch(
                    &self.client,
                    &self.api_base,
                    records,
                    &addresses,
                    batch,
                ));
            }
            let Some((mut batch, outcome)) = in_flight.next().await else {
                break;
            };
            match outcome {
                Outcome::Confirmed => {
                    updated += batch.len();
                    for index in batch {
                        self.confirmed[index] = Some(());
                    }
                }
                Outcome::Rejected
                    if batch.len() > 1 && split_budget > 0 && self.retry_at.is_none() =>
                {
                    // 校验失败时整批回滚。限制二分次数，避免大量错误配置引发请求风暴。
                    split_budget -= 1;
                    let second = batch.split_off(batch.len() / 2);
                    split_queue.push_back(batch);
                    split_queue.push_back(second);
                }
                Outcome::RateLimited(delay) => {
                    warn!("Cloudflare 写入限流，至少等待 {} 秒", delay.as_secs());
                    let deadline = Instant::now() + delay;
                    self.retry_at = self.retry_at.max(Some(deadline));
                    ok = false;
                }
                Outcome::Rejected | Outcome::Failed => {
                    let record = &records[batch[0]];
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

async fn read_limited(mut response: Response, limit: usize) -> Result<Bytes, &'static str> {
    const TOO_LONG: &str = "响应超过长度限制";
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(TOO_LONG);
    }
    // 单块响应直接复用网络缓冲区；解压或分块时按实际收到的字节数限长。
    let mut bytes = Bytes::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "无法读取响应")? {
        if chunk.len() > limit - bytes.len() {
            return Err(TOO_LONG);
        }
        if bytes.is_empty() {
            bytes = chunk;
        } else {
            let mut buffer = BytesMut::from(bytes);
            buffer.extend_from_slice(&chunk);
            bytes = buffer.freeze();
        }
    }
    Ok(bytes)
}

#[derive(Serialize)]
struct Patch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(rename = "type")]
    kind: RecordType,
    name: &'a str,
    ttl: u32,
    proxied: bool,
    content: &'a str,
}

type Addresses = [Option<String>; 2];

impl<'a> Patch<'a> {
    fn new(record: &'a DnsRecord, addresses: &'a Addresses, batch: bool) -> Self {
        Self {
            id: batch.then_some(&record.dns_id),
            kind: record.record_type,
            name: &record.name,
            ttl: record.ttl,
            proxied: record.proxied,
            content: addresses[record.record_type as usize]
                .as_deref()
                .expect("仅调度探测成功的地址族"),
        }
    }
}

struct Patches<'a> {
    records: &'a [DnsRecord],
    addresses: &'a Addresses,
    changes: &'a [usize],
}

impl Serialize for Patches<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.changes
                .iter()
                .map(|&i| Patch::new(&self.records[i], self.addresses, true)),
        )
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
    addresses: &Addresses,
    changes: Vec<usize>,
) -> (Vec<usize>, Outcome) {
    let first = &records[changes[0]];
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
                addresses,
                changes: &changes,
            },
        })
    } else {
        client.patch(url).json(&Patch::new(first, addresses, false))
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
    // 限制服务端指定的退避时间，避免时间戳溢出。
    Some(duration.clamp(Duration::from_secs(1), Duration::from_secs(86_400)))
}

#[cfg(test)]
mod tests;
