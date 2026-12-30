//! Kotlin `DesktopDnsSettings.kt` (`core.dns_settings`, DNS over HTTPS chosen in settings) and
//! `DesktopIPv4FirstDns.kt`. The choice takes effect at the next start, like Kotlin.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use crate::core::storage::Store;

const PRESETS: &[(&str, &str)] = &[
    ("cloudflare", "https://cloudflare-dns.com/dns-query"),
    ("google", "https://dns.google/dns-query"),
    ("quad9", "https://dns.quad9.net/dns-query"),
    ("adguard", "https://dns.adguard-dns.com/dns-query"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection {
    provider: String,
    endpoint: Option<Url>,
}

impl Default for Selection {
    fn default() -> Self {
        Selection { provider: "system".into(), endpoint: None }
    }
}

fn endpoint(provider: &str, custom_url: &str) -> Option<Url> {
    let text = if provider == "custom" { custom_url.trim() } else { PRESETS.iter().find(|(name, _)| *name == provider)?.1 };
    if !text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) || text.chars().count() > 2048 {
        return None;
    }
    let url = Url::parse(text).ok()?;
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none() && url.fragment().is_none()).then_some(url)
}

pub struct DesktopDnsSettings {
    store: Arc<Store>,
    startup: Selection,
}

impl DesktopDnsSettings {
    pub fn new(store: Arc<Store>) -> Self {
        let startup = saved_selection(&store);
        Self { store, startup }
    }

    pub fn provider(&self) -> String {
        saved_selection(&self.store).provider
    }

    pub fn restart_required(&self) -> bool {
        self.startup != saved_selection(&self.store)
    }

    pub fn save(&self, provider: &str, custom_url: &str) -> anyhow::Result<()> {
        let endpoint = endpoint(provider, custom_url);
        anyhow::ensure!(provider == "system" || endpoint.is_some(), "Choose a DNS provider or enter a valid HTTPS URL for Custom DNS.");
        let custom = endpoint.map(|u| u.to_string()).filter(|_| provider == "custom");
        self.store.put_strings(&[("provider", Some(provider)), ("customUrl", custom.as_deref())]);
        Ok(())
    }

    /// The resolver for this run: IPv4 first, over the chosen DoH server when one was saved at startup.
    pub fn resolver(&self) -> Arc<Ipv4FirstResolver> {
        Arc::new(Ipv4FirstResolver::new(self.startup.endpoint.clone()))
    }
}

fn saved_selection(store: &Store) -> Selection {
    let provider = store.get_string("provider").unwrap_or_else(|| "system".into());
    if provider == "system" {
        return Selection::default();
    }
    match endpoint(&provider, &store.get_string("customUrl").unwrap_or_default()) {
        Some(url) => Selection { provider, endpoint: Some(url) },
        None => Selection::default(),
    }
}

pub struct Ipv4FirstResolver {
    doh: Option<(Url, reqwest::Client)>,
}

impl Ipv4FirstResolver {
    pub fn new(doh: Option<Url>) -> Self {
        let doh = doh.and_then(|url| {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .use_rustls_tls()
                .build()
                .ok()?;
            Some((url, client))
        });
        Self { doh }
    }
}

impl Resolve for Ipv4FirstResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let doh = self.doh.clone();
        Box::pin(async move {
            let mut addresses: Vec<IpAddr> = match doh {
                Some((url, client)) => {
                    let (v4, v6) = tokio::join!(query(&client, &url, &host, 1), query(&client, &url, &host, 28));
                    let all: Vec<IpAddr> = v4.into_iter().chain(v6).flatten().collect();
                    if all.is_empty() {
                        return Err("unable to resolve host".into());
                    }
                    all
                }
                None => tokio::net::lookup_host((host.as_str(), 0)).await?.map(|a| a.ip()).collect(),
            };
            addresses.sort_by_key(|a| !a.is_ipv4());
            let addresses: Addrs = Box::new(addresses.into_iter().map(|a| SocketAddr::new(a, 0)));
            Ok(addresses)
        })
    }
}

/// One RFC 8484 POST: record type 1 = A, 28 = AAAA.
async fn query(client: &reqwest::Client, url: &Url, host: &str, record_type: u16) -> Option<Vec<IpAddr>> {
    let body = encode_query(host, record_type)?;
    let response = client
        .post(url.clone())
        .header("Content-Type", "application/dns-message")
        .header("Accept", "application/dns-message")
        .body(body)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    decode_answer(&response.bytes().await.ok()?)
}

fn encode_query(host: &str, record_type: u16) -> Option<Vec<u8>> {
    let mut out = vec![0, 0, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&record_type.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    Some(out)
}

fn skip_name(data: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *data.get(at)? as usize;
        if length == 0 {
            return Some(at + 1);
        }
        if length & 0xc0 == 0xc0 {
            return Some(at + 2);
        }
        at += 1 + length;
    }
}

fn decode_answer(data: &[u8]) -> Option<Vec<IpAddr>> {
    let u16_at = |at: usize| Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
    if u16_at(2)? & 0x000f != 0 {
        return None;
    }
    let mut at = 12;
    for _ in 0..u16_at(4)? {
        at = skip_name(data, at)? + 4;
    }
    let mut addresses = Vec::new();
    for _ in 0..u16_at(6)? {
        at = skip_name(data, at)?;
        let (kind, length) = (u16_at(at)?, u16_at(at + 8)? as usize);
        let value = data.get(at + 10..at + 10 + length)?;
        match (kind, length) {
            (1, 4) => addresses.push(IpAddr::V4(Ipv4Addr::new(value[0], value[1], value[2], value[3]))),
            (28, 16) => addresses.push(IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(value).ok()?))),
            _ => {}
        }
        at += 10 + length;
    }
    Some(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_valid_choices_and_reads_answers() {
        let storage = crate::core::Storage::temporary().unwrap();
        let settings = DesktopDnsSettings::new(storage.store("nuvio_desktop_dns"));
        assert!(settings.save("custom", "http://plain").is_err());
        settings.save("cloudflare", "").unwrap();
        assert_eq!(settings.provider(), "cloudflare");
        assert!(settings.restart_required());
        let mut answer = encode_query("a.b", 1).unwrap();
        answer[7] = 1;
        answer.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 127, 0, 0, 1]);
        assert_eq!(decode_answer(&answer), Some(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
    }
}
