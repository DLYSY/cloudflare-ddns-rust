use std::{collections::HashSet, fs, io, sync::OnceLock};

pub static CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Debug, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum RecordType {
    A,
    AAAA,
}

impl RecordType {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::A => 4,
            Self::AAAA => 6,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpResponseFormat {
    #[default]
    Plain,
    Json,
    Text,
}

#[derive(serde::Deserialize)]
pub struct DnsRecord {
    pub api_token: String,
    pub zone_id: String,
    pub dns_id: String,
    #[serde(rename = "type")]
    pub record_type: RecordType,
    pub name: String,
    pub ttl: u32,
    pub proxied: bool,
}

fn default_delay() -> u64 {
    60
}
fn default_batch_size() -> usize {
    200
}
fn default_max_in_flight() -> usize {
    4
}
fn default_log_level() -> String {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "info"
    }
    .into()
}
fn default_ipv4_url() -> url::Url {
    url::Url::parse("https://ipv4.icanhazip.com/").unwrap()
}
fn default_ipv6_url() -> url::Url {
    url::Url::parse("https://ipv6.icanhazip.com/").unwrap()
}

#[derive(serde::Deserialize)]
pub struct Config {
    #[serde(default = "default_delay")]
    pub delay: u64,
    #[serde(default, alias = "mutli_thread")]
    pub multi_thread: bool,
    #[serde(default = "default_log_level")]
    pub log_level: String,
    #[serde(default = "default_ipv4_url")]
    pub ipv4_url: url::Url,
    #[serde(default = "default_ipv6_url")]
    pub ipv6_url: url::Url,
    #[serde(default)]
    pub ip_response_format: IpResponseFormat,
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    #[serde(default = "default_max_in_flight")]
    pub max_in_flight: usize,
    #[serde(rename = "dns_records")]
    pub records: Vec<DnsRecord>,
}

impl Config {
    pub fn init(datadir: &std::path::Path) -> Result<(), String> {
        let toml_path = datadir.join("config.toml");
        let json_path = datadir.join("config.json");
        let config = match fs::read(&toml_path) {
            Ok(bytes) => toml::from_slice::<Self>(&bytes)
                .map_err(|e| format!("config.toml 格式不正确 | {}", e.message()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let file =
                    fs::File::open(json_path).map_err(|e| format!("无法读取 config.json | {e}"))?;
                serde_json::from_reader(io::BufReader::new(file))
                    .map_err(|e| format!("config.json 格式不正确 | {e}"))?
            }
            Err(e) => return Err(format!("无法读取 config.toml | {e}")),
        };
        config.validate()?;
        CONFIG.set(config).map_err(|_| "Config 已经初始化".into())
    }

    fn validate(&self) -> Result<(), String> {
        if !(1..=200).contains(&self.batch_size) {
            return Err("batch_size 必须在 1 到 200 之间".into());
        }
        if !(1..=32).contains(&self.max_in_flight) {
            return Err("max_in_flight 必须在 1 到 32 之间".into());
        }
        let mut ids = HashSet::with_capacity(self.records.len());
        for record in &self.records {
            if !ids.insert((&record.zone_id, &record.dns_id)) {
                return Err("配置包含重复的 zone_id / dns_id".into());
            }
        }
        Ok(())
    }
}
