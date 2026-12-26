use anyhow::anyhow;
use log::{debug, error, trace};
use regex::{Regex, RegexBuilder};
use std::sync::{LazyLock, OnceLock};
use std::{fs, io};

pub static CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Debug, serde::Deserialize, Clone, Copy, PartialEq)]
pub enum RecordType {
    A,
    AAAA,
}
impl RecordType {
    pub fn as_str(&self) -> &'static str {
        match self {
            RecordType::A => "A",
            RecordType::AAAA => "AAAA",
        }
    }
    pub fn as_u8(&self) -> u8 {
        match self {
            RecordType::A => 4,
            RecordType::AAAA => 6,
        }
    }
    pub fn re(&self) -> &'static Regex {
        static RE_IPV4: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])\.){3}(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])").unwrap()
        });
        static RE_IPV6: LazyLock<Regex> = LazyLock::new(|| {
            RegexBuilder::new(
                r"\b(?:[A-F0-9]{1,4}:){7}[A-F0-9]{1,4}\b|\b(?:[A-F0-9]{1,4}:)*:[A-F0-9]{1,4}\b",
            )
            .case_insensitive(true)
            .build()
            .unwrap()
        });
        match self {
            RecordType::A => &RE_IPV4,
            RecordType::AAAA => &RE_IPV6,
        }
    }
}

#[derive(Debug, serde::Deserialize)]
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

fn get_default_delay() -> u64 {
    60
}
fn get_default_multi_thread() -> bool {
    false
}
fn get_default_log_level() -> String {
    if cfg!(debug_assertions) {
        "debug".to_string()
    } else {
        "info".to_string()
    }
}
fn get_default_ipv4_url() -> url::Url {
    url::Url::parse("https://ipv4.icanhazip.com/").unwrap()
}
fn get_default_ipv6_url() -> url::Url {
    url::Url::parse("https://ipv6.icanhazip.com/").unwrap()
}

#[derive(Debug, serde::Deserialize)]
pub struct RawConfig {
    #[serde(default = "get_default_delay")]
    pub delay: u64,
    #[serde(default = "get_default_multi_thread")]
    pub multi_thread: bool,
    #[serde(default = "get_default_log_level")]
    pub log_level: String,
    #[serde(default = "get_default_ipv4_url")]
    pub ipv4_url: url::Url,
    #[serde(default = "get_default_ipv6_url")]
    pub ipv6_url: url::Url,
    pub dns_records: Vec<DnsRecord>,
}

enum ConfigFile {
    Json(fs::File),
    Toml(Vec<u8>),
}
impl ConfigFile {
    fn parse(self) -> anyhow::Result<RawConfig> {
        match self {
            ConfigFile::Json(f) => serde_json::from_reader(io::BufReader::new(f))
                .map_err(|e| anyhow!("config.json 格式不正确 | {}", e)),
            ConfigFile::Toml(f) => toml::from_slice::<RawConfig>(&f)
                .map_err(|e| anyhow!("config.toml 格式不正确 | {}", e)),
        }
    }
}

#[derive(Debug)]
pub struct Config {
    pub delay: u64,
    pub multi_thread: bool,
    pub log_level: String,
    pub ipv4_url: url::Url,
    pub ipv6_url: url::Url,
    pub ipv4_records: Vec<DnsRecord>,
    pub ipv6_records: Vec<DnsRecord>,
}

impl Config {
    pub fn init(datadir: &std::path::PathBuf) -> anyhow::Result<()> {
        let config_file = if datadir.join("config.toml").exists() {
            trace!("找到 config.toml");
            ConfigFile::Toml(fs::read(datadir.join("config.toml")).unwrap())
        } else if datadir.join("config.json").exists() {
            trace!("找到 config.json");
            ConfigFile::Json(fs::File::open(datadir.join("config.json")).unwrap())
        } else {
            error!("找不到 config.toml 或 config.json");
            return Err(anyhow!("找不到 config.toml 或 config.json"));
        };

        match config_file.parse() {
            Ok(raw_config) => {
                debug!("成功解析配置文件");
                let (ipv4_records, ipv6_records) = raw_config
                    .dns_records
                    .into_iter()
                    .partition(|record| record.record_type == RecordType::A);

                CONFIG
                    .set(Config {
                        delay: raw_config.delay,
                        multi_thread: raw_config.multi_thread,
                        log_level: raw_config.log_level,
                        ipv4_url: raw_config.ipv4_url,
                        ipv6_url: raw_config.ipv6_url,
                        ipv4_records: ipv4_records,
                        ipv6_records: ipv6_records,
                    })
                    .expect("Config should only be set once");
            }
            Err(e) => {
                error!("{}", e);
                return Err(anyhow!(e));
            }
        }
        Ok(())
    }
}
