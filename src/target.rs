use crate::error::{AppError, Result};
use crate::peer::Peer;
use localsend::discovery::StatefulDevice;
use localsend::model::discovery::ProtocolType;
use serde::Serialize;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::Duration;

const DEFAULT_PORT: u16 = 53317;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TargetSpec {
    Endpoint {
        host: String,
        port: u16,
        protocol: ProtocolType,
    },
    Alias(String),
    Fingerprint(String),
    Auto(String),
}

impl TargetSpec {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Err(AppError::input("--to cannot be empty"));
        }
        if let Some(alias) = value.strip_prefix("alias:") {
            return nonempty(alias, "alias").map(Self::Alias);
        }
        if let Some(fingerprint) = value.strip_prefix("fingerprint:") {
            return nonempty(fingerprint, "fingerprint").map(Self::Fingerprint);
        }
        if value.starts_with("https://") || value.starts_with("http://") {
            let url = url::Url::parse(value)
                .map_err(|error| AppError::input(format!("invalid target URL: {error}")))?;
            if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
                return Err(AppError::input(
                    "target URL must not contain a path, query, or fragment",
                ));
            }
            let host = url
                .host_str()
                .ok_or_else(|| AppError::input("target URL has no host"))?
                .to_string();
            let protocol = match url.scheme() {
                "https" => ProtocolType::Https,
                "http" => ProtocolType::Http,
                _ => unreachable!(),
            };
            return Ok(Self::Endpoint {
                host,
                port: url.port().unwrap_or(DEFAULT_PORT),
                protocol,
            });
        }
        if let Some(rest) = value.strip_prefix('[')
            && let Some((host, suffix)) = rest.split_once(']')
        {
            let port = match suffix {
                "" => DEFAULT_PORT,
                suffix if suffix.starts_with(':') => suffix[1..]
                    .parse::<u16>()
                    .map_err(|error| AppError::input(format!("invalid target port: {error}")))?,
                _ => return Err(AppError::input("invalid bracketed IPv6 target")),
            };
            return Ok(Self::Endpoint {
                host: nonempty(host, "host")?,
                port,
                protocol: ProtocolType::Https,
            });
        }
        if let Ok(address) = SocketAddr::from_str(value) {
            return Ok(Self::Endpoint {
                host: address.ip().to_string(),
                port: address.port(),
                protocol: ProtocolType::Https,
            });
        }
        if let Ok(ip) = IpAddr::from_str(value) {
            return Ok(Self::Endpoint {
                host: ip.to_string(),
                port: DEFAULT_PORT,
                protocol: ProtocolType::Https,
            });
        }
        if let Some((address, scope)) = value.split_once('%')
            && address.parse::<std::net::Ipv6Addr>().is_ok()
            && scope.parse::<u32>().is_ok()
        {
            return Ok(Self::Endpoint {
                host: value.to_string(),
                port: DEFAULT_PORT,
                protocol: ProtocolType::Https,
            });
        }
        if value.matches(':').count() == 1
            && let Some((host, port)) = value.rsplit_once(':')
            && let Ok(port) = port.parse::<u16>()
        {
            return Ok(Self::Endpoint {
                host: nonempty(host, "host")?,
                port,
                protocol: ProtocolType::Https,
            });
        }
        Ok(Self::Auto(value.to_string()))
    }
}

pub async fn resolve(peer: &mut Peer, value: &str, timeout: Duration) -> Result<StatefulDevice> {
    match TargetSpec::parse(value)? {
        TargetSpec::Endpoint {
            host,
            port,
            protocol,
        } => {
            let result =
                tokio::time::timeout(timeout, peer.discovery.discover(&host, port, protocol))
                    .await
                    .map_err(|_| AppError::target(format!("timed out contacting {host}:{port}")))?
                    .map_err(AppError::from_client)?;
            result.ok_or_else(|| AppError::target("target resolved to this lsend process"))
        }
        selector => {
            let devices = peer.discover_window(timeout, true).await;
            select(devices, selector)
        }
    }
}

fn select(devices: Vec<StatefulDevice>, selector: TargetSpec) -> Result<StatefulDevice> {
    let matches: Vec<StatefulDevice> = devices
        .into_iter()
        .filter(|stored| match &selector {
            TargetSpec::Alias(alias) => stored.device.alias.eq_ignore_ascii_case(alias),
            TargetSpec::Fingerprint(fingerprint) => {
                stored.device.fingerprint.eq_ignore_ascii_case(fingerprint)
            }
            TargetSpec::Auto(value) => {
                stored.device.alias.eq_ignore_ascii_case(value)
                    || stored.device.fingerprint.eq_ignore_ascii_case(value)
            }
            TargetSpec::Endpoint { .. } => false,
        })
        .collect();
    match matches.len() {
        0 => Err(AppError::target(format!(
            "no discovered device matched {}",
            selector_label(&selector)
        ))),
        1 => Ok(matches.into_iter().next().unwrap()),
        count => Err(AppError::Ambiguous(format!(
            "{count} devices matched {}; use fingerprint:<value>",
            selector_label(&selector)
        ))),
    }
}

fn selector_label(selector: &TargetSpec) -> String {
    match selector {
        TargetSpec::Alias(value) => format!("alias {value:?}"),
        TargetSpec::Fingerprint(value) => format!("fingerprint {value:?}"),
        TargetSpec::Auto(value) => format!("{value:?}"),
        TargetSpec::Endpoint { host, port, .. } => format!("{host}:{port}"),
    }
}

fn nonempty(value: &str, name: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        Err(AppError::input(format!("{name} cannot be empty")))
    } else {
        Ok(value.to_string())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub alias: String,
    pub version: String,
    pub device_model: Option<String>,
    pub device_type: Option<String>,
    pub fingerprint: String,
    pub channels: Vec<ChannelView>,
    pub download: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub host: String,
    pub port: u16,
    pub protocol: String,
}

impl From<&StatefulDevice> for DeviceView {
    fn from(stored: &StatefulDevice) -> Self {
        let channels = stored
            .get_ranked_channels()
            .into_iter()
            .filter_map(|channel| channel.http())
            .map(|channel| ChannelView {
                host: channel.host.clone(),
                port: channel.port,
                protocol: channel.protocol.as_str().to_string(),
            })
            .collect();
        Self {
            alias: stored.device.alias.clone(),
            version: stored.device.version.clone(),
            device_model: stored.device.device_model.clone(),
            device_type: stored
                .device
                .device_type
                .as_ref()
                .map(|kind| format!("{kind:?}").to_ascii_lowercase()),
            fingerprint: stored.device.fingerprint.clone(),
            channels,
            download: stored.device.download,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_explicit_targets_without_confusing_aliases() {
        assert_eq!(
            TargetSpec::parse("alias:my:phone").unwrap(),
            TargetSpec::Alias("my:phone".to_string())
        );
        assert_eq!(
            TargetSpec::parse("192.0.2.3:4444").unwrap(),
            TargetSpec::Endpoint {
                host: "192.0.2.3".to_string(),
                port: 4444,
                protocol: ProtocolType::Https,
            }
        );
        assert_eq!(
            TargetSpec::parse("http://host.test:1234").unwrap(),
            TargetSpec::Endpoint {
                host: "host.test".to_string(),
                port: 1234,
                protocol: ProtocolType::Http,
            }
        );
        assert_eq!(
            TargetSpec::parse("[fe80::1%3]:54444").unwrap(),
            TargetSpec::Endpoint {
                host: "fe80::1%3".to_string(),
                port: 54444,
                protocol: ProtocolType::Https,
            }
        );
        assert_eq!(
            TargetSpec::parse("fe80::1%3").unwrap(),
            TargetSpec::Endpoint {
                host: "fe80::1%3".to_string(),
                port: DEFAULT_PORT,
                protocol: ProtocolType::Https,
            }
        );
    }
}
