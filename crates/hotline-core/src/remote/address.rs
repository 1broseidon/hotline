//! Shared URL, IP, and relay address validators used by `client.rs`,
//! `space_relay.rs`, and `network.rs`.

use std::net::IpAddr;
use url::{Host, Url};

/// Whether `ip` is one machine another desk may be at: never unspecified,
/// multicast, broadcast, link-local, or loopback (unless `loopback`).
/// IPv4-mapped IPv6 addresses are held to the IPv4 rules.
pub(super) fn dialable_ip(ip: IpAddr, loopback: bool) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || (ip.is_loopback() && !loopback))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => dialable_ip(ip.into(), loopback),
            None => {
                !(ip.is_unspecified()
                    || ip.is_multicast()
                    || ip.is_unicast_link_local()
                    || (ip.is_loopback() && !loopback))
            }
        },
    }
}

/// Whether a local interface address is safe to advertise to remote peers
/// (loopback, link-local, and IPv4-mapped IPv6 are excluded).
pub(super) fn reachable_ip(ip: IpAddr) -> bool {
    !matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some()) && dialable_ip(ip, false)
}

/// Parses `base` as an HTTPS URL with a host and no credentials, query, or
/// fragment, then appends `/<path>`.
pub(super) fn endpoint(base: &str, path: &str) -> Result<Url, String> {
    let mut url = Url::parse(base).map_err(|_| "Invalid desk URL.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("A desk URL must use HTTPS without credentials, query or fragment.".into());
    }
    url.set_path(&format!("{}/{path}", url.path().trim_end_matches('/')));
    Ok(url)
}

/// The same shape accepted by the phone: HTTPS, an optional base path, and
/// `/relay/<deskId>`. Discovery comes from Noise, never from TLS or a redirect.
pub(super) fn relay_endpoint(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() > 512 {
        return None;
    }
    endpoint(raw, "v2").ok()?;
    let url = Url::parse(raw).ok()?;
    let path = url.path().trim_end_matches('/');
    let parts: Vec<_> = path.strip_prefix('/')?.split('/').collect();
    let (id, base) = parts.split_last()?;
    let (relay, prefix) = base.split_last()?;
    if *relay != "relay"
        || id.is_empty()
        || id.len() > 64
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !prefix.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
        })
    {
        return None;
    }
    Some(format!("{}{path}", url.origin().ascii_serialization()))
}

/// Validates a Space Relay public HTTPS base URL (no trailing slash, no
/// private/link-local/CGNAT/ULA/mDNS addresses unless `loopback` is true).
pub(super) fn public_https_base(base: &str, loopback: bool) -> bool {
    if base.len() > 260
        || !base.starts_with("https://")
        || base.ends_with('/')
        || base.contains(['@', '?', '#', '\\', '%'])
    {
        return false;
    }
    let Some(url) = Url::parse(base).ok() else {
        return false;
    };
    let public = match url.host() {
        Some(Host::Domain(domain)) => {
            let name = domain.trim_end_matches('.');
            name.contains('.')
                && name
                    .rsplit_once('.')
                    .is_none_or(|(_, suffix)| suffix != "local")
                && !name.ends_with(".internal")
                && !name.ends_with(".home.arpa")
        }
        Some(Host::Ipv4(ip)) => {
            dialable_ip(ip.into(), loopback)
                && !(ip.is_private()
                    || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])))
        }
        Some(Host::Ipv6(ip)) => {
            dialable_ip(ip.into(), loopback)
                && !ip.is_unique_local()
                && ip.to_ipv4_mapped().is_none()
        }
        None => false,
    };
    if !public || url.port() == Some(0) {
        return false;
    }
    let normalized = url.as_str().trim_end_matches('/');
    let raw = format!("{base}/relay/probe");
    normalized == base
        && !url
            .path()
            .split('/')
            .any(|s| matches!(s, "." | ".." | "relay"))
        && super::client::dial_back_at(
            crate::contract::LinkReach {
                url: None,
                public: None,
                relay: Some(raw.clone()),
            },
            "probe",
            loopback,
        )
        .is_some_and(|r| r.relay.as_ref() == Some(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ips_endpoints_relays_and_public_bases() {
        assert!(!dialable_ip("0.0.0.0".parse().unwrap(), true));
        assert!(!dialable_ip("169.254.1.1".parse().unwrap(), true));
        assert!(!dialable_ip("127.0.0.1".parse().unwrap(), false));
        assert!(dialable_ip("127.0.0.1".parse().unwrap(), true));
        assert!(!dialable_ip("::ffff:127.0.0.1".parse().unwrap(), false));
        assert!(!reachable_ip("::ffff:198.51.100.1".parse().unwrap()));
        assert!(reachable_ip("198.51.100.1".parse().unwrap()));

        assert!(endpoint("https://desk.example", "v2").is_ok());
        assert!(endpoint("http://desk.example", "v2").is_err());
        assert!(endpoint("https://user@desk.example", "v2").is_err());
        assert!(endpoint("https://desk.example?x=1", "v2").is_err());

        assert_eq!(
            relay_endpoint("https://relay.example/base/relay/desk-1/"),
            Some("https://relay.example/base/relay/desk-1".into())
        );
        assert_eq!(relay_endpoint("https://relay.example/other/desk-1"), None);

        assert!(public_https_base("https://relay.example", false));
        assert!(!public_https_base("https://192.168.1.5", false));
        assert!(!public_https_base("https://100.64.0.1", false));
        assert!(!public_https_base("https://box.local", false));
        assert!(public_https_base("https://127.0.0.1:8443", true));
        assert!(!public_https_base("https://127.0.0.1:8443", false));
        assert!(!public_https_base("https://relay.example/relay", false));
    }
}
