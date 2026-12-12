use serde::de::{Deserializer, SeqAccess, Visitor};
use std::{collections::HashSet, fs, io, sync::Arc};

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq)]
pub enum RecordType {
    A,
    AAAA,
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
    pub api_token: Arc<str>,
    pub zone_id: Arc<str>,
    pub dns_id: String,
    #[serde(rename = "type")]
    pub record_type: RecordType,
    pub name: String,
    pub ttl: u32,
    pub proxied: bool,
}

// 边解析边共享重复的令牌和区域，避免先加载所有副本再去重的内存峰值。
fn read_records<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<DnsRecord>, D::Error> {
    struct Records;
    impl<'de> Visitor<'de> for Records {
        type Value = Vec<DnsRecord>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("DNS 记录数组")
        }

        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let mut records = Vec::new();
            let mut shared = HashSet::<Arc<str>>::new();
            while let Some(mut record) = seq.next_element::<DnsRecord>()? {
                for field in [&mut record.api_token, &mut record.zone_id] {
                    if let Some(existing) = shared.get(field) {
                        *field = existing.clone();
                    } else {
                        shared.insert(field.clone());
                    }
                }
                records.push(record);
            }
            Ok(records)
        }
    }
    input.deserialize_seq(Records)
}

#[derive(serde::Deserialize)]
#[serde(default)]
pub struct Config {
    pub delay: u64,
    #[serde(alias = "mutli_thread")]
    pub multi_thread: bool,
    pub log_level: String,
    pub ipv4_url: url::Url,
    pub ipv6_url: url::Url,
    pub ip_response_format: IpResponseFormat,
    pub batch_size: usize,
    pub max_in_flight: usize,
    #[serde(rename = "dns_records", deserialize_with = "read_records")]
    pub records: Vec<DnsRecord>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            delay: 60,
            multi_thread: false,
            log_level: if cfg!(debug_assertions) {
                "debug"
            } else {
                "info"
            }
            .into(),
            ipv4_url: "https://ipv4.icanhazip.com/".parse().unwrap(),
            ipv6_url: "https://ipv6.icanhazip.com/".parse().unwrap(),
            ip_response_format: IpResponseFormat::Plain,
            batch_size: 200,
            max_in_flight: 4,
            records: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(datadir: &std::path::Path) -> Result<Self, String> {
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
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        if self.records.is_empty() {
            return Err("未配置任何 dns_records".into());
        }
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
