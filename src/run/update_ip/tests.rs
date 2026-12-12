use super::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Default)]
struct State {
    requests: Vec<Request>,
    v4_alt: bool,
    fail: Option<&'static str>,
    in_flight: usize,
    peak_in_flight: usize,
}

struct Request {
    method: String,
    path: String,
    auth: String,
    json: Value,
}

struct Mock {
    base: Url,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Mock {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, shared.clone()));
            }
        });
        Self { base, state, task }
    }

    fn config(&self, count: usize) -> Config {
        Config {
            delay: 60,
            multi_thread: false,
            log_level: "off".into(),
            ipv4_url: self.base.join("ip4").unwrap(),
            ipv6_url: self.base.join("ip6").unwrap(),
            ip_response_format: IpResponseFormat::Plain,
            batch_size: 200,
            max_in_flight: 4,
            records: (0..count)
                .map(|i| DnsRecord {
                    api_token: "test-token".into(),
                    zone_id: "test-zone".into(),
                    dns_id: i.to_string(),
                    record_type: if i % 2 == 0 {
                        RecordType::A
                    } else {
                        RecordType::AAAA
                    },
                    name: format!("test-{i}.invalid"),
                    ttl: 180,
                    proxied: false,
                })
                .collect(),
        }
    }

    fn updater<'a>(&self, config: &'a Config) -> Updater<'a> {
        let client = Client::builder()
            // The fixture is HTTP-only; do not require system CAs in the test image.
            .tls_certs_only([])
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Updater::with_client(config, client, self.base.join("client/v4/").unwrap())
    }

    fn take_writes(&self) -> Vec<Request> {
        std::mem::take(&mut self.state.lock().unwrap().requests)
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(socket: TcpStream, shared: Arc<Mutex<State>>) -> std::io::Result<()> {
    let mut stream = BufReader::new(socket);
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    if line.is_empty() {
        return Ok(());
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap().to_owned();
    let path = parts.next().unwrap().to_owned();
    let mut length = 0;
    let mut auth = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 || line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
        if name.eq_ignore_ascii_case("authorization") {
            auth = value.trim().into();
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    let write = method != "GET";
    let (status, extra, content) = {
        let mut state = shared.lock().unwrap();
        if !write {
            let ip = if path == "/ip6" {
                "2001:db8::1:2\n"
            } else if state.v4_alt {
                "198.51.100.2\n"
            } else {
                "198.51.100.1\n"
            };
            if path == "/too-big" {
                ("200 OK", "", "a".repeat(PROBE_LIMIT + 1))
            } else {
                ("200 OK", "", ip.to_owned())
            }
        } else {
            let json: Value = serde_json::from_slice(&body).unwrap();
            let has_zero = path.ends_with("/0")
                || json["patches"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|r| r["id"] == "0"));
            state.requests.push(Request {
                method,
                path,
                auth,
                json,
            });
            state.in_flight += 1;
            state.peak_in_flight = state.peak_in_flight.max(state.in_flight);
            let (code, headers, payload) = match (state.fail, has_zero) {
                (Some("validation"), true) => {
                    ("422 Unprocessable Entity", "", json!({"success":false}))
                }
                (Some("soft"), true) => ("200 OK", "", json!({"success":false})),
                (Some("rate"), _) => (
                    "429 Too Many Requests",
                    "Retry-After: 120\r\n",
                    json!({"success":false}),
                ),
                _ => ("200 OK", "", json!({"success":true})),
            };
            (code, headers, payload.to_string())
        }
    };
    if write {
        tokio::time::sleep(Duration::from_millis(2)).await;
        shared.lock().unwrap().in_flight -= 1;
    }
    let response = format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{content}",
        content.len()
    );
    stream.get_mut().write_all(response.as_bytes()).await
}

#[test]
fn parses_complete_addresses_only() {
    assert_eq!(
        parse_ip(
            b"2001:db8::1:2\n",
            RecordType::AAAA,
            IpResponseFormat::Plain
        ),
        Some("2001:db8::1:2".parse().unwrap())
    );
    assert_eq!(
        parse_ip(br#"{"ip":"::1"}"#, RecordType::AAAA, IpResponseFormat::Json),
        Some("::1".parse().unwrap())
    );
    assert!(parse_ip(b"::", RecordType::AAAA, IpResponseFormat::Plain).is_none());
    assert!(parse_ip(b"::1", RecordType::A, IpResponseFormat::Plain).is_none());
    assert!(
        parse_ip(
            b"IP: 198.51.100.1, then 198.51.100.2",
            RecordType::A,
            IpResponseFormat::Text
        )
        .is_none()
    );
    assert!(
        parse_ip(
            b"banner 999.198.51.100.1",
            RecordType::A,
            IpResponseFormat::Text
        )
        .is_none()
    );
}

#[tokio::test]
async fn batches_both_families_and_skips_unchanged() {
    let mock = Mock::new().await;
    let config = mock.config(100);
    let mut updater = mock.updater(&config);
    updater.tick().await.unwrap();
    let writes = mock.take_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].method, "POST");
    assert_eq!(
        writes[0].path,
        "/client/v4/zones/test-zone/dns_records/batch"
    );
    assert_eq!(writes[0].auth, "Bearer test-token");
    let patches = writes[0].json["patches"].as_array().unwrap();
    assert_eq!(patches.len(), 100);
    assert_eq!(patches[1]["content"], "2001:db8::1:2");
    assert_eq!(patches[1]["id"], "1");
    updater.tick().await.unwrap();
    assert!(mock.take_writes().is_empty());
    mock.state.lock().unwrap().v4_alt = true;
    updater.tick().await.unwrap();
    let writes = mock.take_writes();
    assert_eq!(writes.len(), 1);
    let patches = writes[0].json["patches"].as_array().unwrap();
    assert_eq!(patches.len(), 50);
    assert!(patches.iter().all(|p| p["content"] == "198.51.100.2"));
}

#[tokio::test]
async fn chunks_and_separates_zones_and_credentials_with_bounded_concurrency() {
    let mock = Mock::new().await;
    let mut config = mock.config(1000);
    config.max_in_flight = 2;
    config.records[999].zone_id = "other-zone".into();
    config.records[998].api_token = "other-token".into();
    mock.updater(&config).tick().await.unwrap();
    let requests = mock.take_writes();
    assert_eq!(requests.len(), 7); // five chunks plus two single-record groups
    assert_eq!(mock.state.lock().unwrap().peak_in_flight, 2);
    assert!(
        requests
            .iter()
            .any(|r| r.path == "/client/v4/zones/other-zone/dns_records/999")
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.auth == "Bearer other-token")
            .count(),
        1
    );
    assert!(
        requests
            .iter()
            .filter_map(|r| r.json["patches"].as_array())
            .all(|p| p.len() <= 200)
    );
}

#[tokio::test]
async fn failed_batch_isolates_invalid_record_and_retries_only_it() {
    let mock = Mock::new().await;
    mock.state.lock().unwrap().fail = Some("validation");
    let config = mock.config(100);
    let mut updater = mock.updater(&config);
    assert!(updater.tick().await.is_err());
    assert!(mock.take_writes().len() <= 17);
    assert!(updater.confirmed[0].is_none());
    assert!(updater.confirmed[1..].iter().all(Option::is_some));
    assert!(updater.tick().await.is_err());
    let writes = mock.take_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].method, "PATCH");
    assert!(writes[0].path.ends_with("/0"));
    assert!(writes[0].json.get("id").is_none());
}

#[tokio::test]
async fn http_200_without_api_success_does_not_confirm() {
    let mock = Mock::new().await;
    mock.state.lock().unwrap().fail = Some("soft");
    let config = mock.config(1);
    let mut updater = mock.updater(&config);
    assert!(updater.tick().await.is_err());
    assert!(updater.confirmed[0].is_none());
    mock.state.lock().unwrap().fail = None;
    updater.tick().await.unwrap();
    assert_eq!(mock.take_writes().len(), 2);
}

#[tokio::test]
async fn rechecks_after_an_unconfirmed_write_even_if_ip_reverts() {
    let mock = Mock::new().await;
    let config = mock.config(1);
    let mut updater = mock.updater(&config);
    updater.tick().await.unwrap();
    {
        let mut state = mock.state.lock().unwrap();
        state.v4_alt = true;
        state.fail = Some("soft");
    }
    assert!(updater.tick().await.is_err());
    {
        let mut state = mock.state.lock().unwrap();
        state.v4_alt = false;
        state.fail = None;
    }
    updater.tick().await.unwrap();
    let requests = mock.take_writes();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].json["content"], "198.51.100.1");
}

#[tokio::test]
async fn rate_limit_stops_scheduling_and_honors_retry_after() {
    let mock = Mock::new().await;
    mock.state.lock().unwrap().fail = Some("rate");
    let mut config = mock.config(4);
    config.batch_size = 1;
    config.max_in_flight = 1;
    let mut updater = mock.updater(&config);
    assert!(updater.tick().await.is_err());
    assert!(updater.retry_at.unwrap() - Instant::now() > Duration::from_secs(110));
    assert!(updater.tick().await.is_err());
    assert_eq!(mock.take_writes().len(), 1);
    assert_eq!(
        retry_delay("Sat, 01 Jan 2000 00:00:00 GMT"),
        Some(Duration::from_secs(1))
    );
}

#[tokio::test]
async fn rejects_oversize_probe_before_writing() {
    let mock = Mock::new().await;
    let mut config = mock.config(1);
    config.ipv4_url = mock.base.join("too-big").unwrap();
    assert!(mock.updater(&config).tick().await.is_err());
    assert!(mock.take_writes().is_empty());
}

// Run in a fresh process per configuration if comparing Linux RSS/HWM.
#[tokio::test]
#[ignore = "manual loopback benchmark"]
async fn benchmark_rounds() {
    let number = |name: &str, default| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let count = number("DDNS_BENCH_RECORDS", 100);
    let mock = Mock::new().await;
    let mut config = mock.config(count);
    config.batch_size = number("DDNS_BENCH_BATCH_SIZE", 200);
    for record in &mut config.records {
        record.record_type = RecordType::A;
    }
    let mut updater = mock.updater(&config);
    updater.tick().await.unwrap();
    mock.take_writes();
    for (scenario, changed) in [("unchanged", false), ("changed", true)] {
        let mut samples = Vec::new();
        let mut write_count = 0;
        for i in 0..20 {
            if changed {
                mock.state.lock().unwrap().v4_alt = i % 2 == 0;
            }
            let start = Instant::now();
            updater.tick().await.unwrap();
            samples.push(start.elapsed());
            write_count += mock.take_writes().len();
        }
        samples.sort_unstable();
        println!(
            "{scenario} records={count} batch_size={} writes/round={} p95={:.3}ms",
            config.batch_size,
            write_count / 20,
            samples[18].as_secs_f64() * 1000.
        );
        #[cfg(target_os = "linux")]
        for line in std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("VmRSS:") || line.starts_with("VmHWM:"))
        {
            println!("{line}");
        }
    }
}
