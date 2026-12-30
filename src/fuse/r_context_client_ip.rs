/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::FuseRContext;
use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{LazyLock, RwLock};

#[derive(Clone, Debug)]
enum IpMatcher {
    Any,
    Exact(IpAddr),
    V4Prefix { octets: [u8; 4], len: u8 },
    V4Cidr { network: u32, mask: u32 },
    V6Cidr { network: u128, mask: u128 },
}

impl IpMatcher {
    fn parse(spec: &str) -> Option<Self> {
        let s = spec.trim();
        if s.is_empty() {
            return None;
        }
        if s == "*" {
            return Some(Self::Any);
        }
        if let Some((ip_part, prefix_part)) = s.split_once('/') {
            let ip: IpAddr = ip_part.trim().parse().ok()?;
            let prefix: u32 = prefix_part.trim().parse().ok()?;
            match ip {
                IpAddr::V4(v4) if prefix <= 32 => {
                    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
                    Some(Self::V4Cidr { network: u32::from(v4) & mask, mask })
                }
                IpAddr::V6(v6) if prefix <= 128 => {
                    let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
                    Some(Self::V6Cidr { network: u128::from(v6) & mask, mask })
                }
                _ => None,
            }
        } else if s.contains('*') {
            // Wildcard IPv4 prefix: e.g. "10.*", "10.0.*", "192.168.1.*"
            let parts: Vec<&str> = s.split('.').collect();
            if parts.len() < 2 || parts.len() > 4 || parts.last().copied() != Some("*") {
                return None;
            }
            let prefix_parts = &parts[..parts.len() - 1];
            let mut octets = [0u8; 4];
            for (idx, part) in prefix_parts.iter().enumerate() {
                if part.contains('*') || part.is_empty() {
                    return None;
                }
                octets[idx] = part.parse::<u8>().ok()?;
            }
            Some(Self::V4Prefix { octets, len: prefix_parts.len() as u8 })
        } else {
            s.parse::<IpAddr>().ok().map(Self::Exact)
        }
    }

    fn matches(&self, ip: IpAddr) -> bool {
        let ip = normalize_ip(ip);
        match (self, ip) {
            (Self::Any, _) => true,
            (Self::Exact(a), b) => normalize_ip(*a) == b,
            (Self::V4Prefix { octets, len }, IpAddr::V4(v4)) => {
                let n = *len as usize;
                v4.octets()[..n] == octets[..n]
            }
            (Self::V4Cidr { network, mask }, IpAddr::V4(v4)) => (u32::from(v4) & mask) == *network,
            (Self::V6Cidr { network, mask }, IpAddr::V6(v6)) => (u128::from(v6) & mask) == *network,
            _ => false,
        }
    }

    /// Matches intermediate proxy hops inside X-Forwarded-For.
    /// `Any` ("*") trusts the direct TCP peer but does not classify arbitrary public client IPs as proxies.
    fn matches_as_hop(&self, ip: IpAddr) -> bool {
        if matches!(self, Self::Any) {
            return false;
        }
        self.matches(ip)
    }
}

static TRUSTED_PROXIES: LazyLock<RwLock<Vec<IpMatcher>>> = LazyLock::new(|| RwLock::new(Vec::new()));

/// Configures trusted reverse-proxy IPs, IPv4 wildcards, or CIDRs
/// (e.g. `"127.0.0.1"`, `"10.0.*"`, `"*"`, `"10.0.0.0/8"`, `"127.0.0.1/32"`).
/// When non-empty, forwarding headers (`X-Forwarded-For`, `CF-Connecting-IP`, etc.) are ONLY
/// honored when the direct TCP peer address matches this allowlist.
pub fn set_trusted_proxies(proxies: Vec<String>) {
    let parsed: Vec<IpMatcher> = proxies.iter().filter_map(|p| IpMatcher::parse(p)).collect();
    let mut guard = TRUSTED_PROXIES.write().unwrap_or_else(|p| p.into_inner());
    *guard = parsed;
}

/// Returns whether the given peer IP is trusted according to `TRUSTED_PROXIES` (empty allowlist = true).
pub fn is_trusted_proxy_ip(peer_ip: Option<IpAddr>) -> bool {
    let trusted = TRUSTED_PROXIES.read().unwrap_or_else(|p| p.into_inner());
    if trusted.is_empty() { true } else { peer_ip.is_some_and(|p| trusted.iter().any(|m| m.matches(p))) }
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                IpAddr::V4(v4)
            } else {
                IpAddr::V6(v6)
            }
        }
        v4 => v4,
    }
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn is_private_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64; // 100.64.0.0/10
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || is_cgnat || v4 == Ipv4Addr::BROADCAST
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6 == Ipv6Addr::LOCALHOST
        }
    }
}

fn parse_valid_ip(raw: &str) -> Option<IpAddr> {
    let trimmed = raw.trim().trim_matches('"');
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Some(normalize_ip(ip));
    }
    // Handle [ipv6]:port or ipv4:port
    if let Ok(sock) = trimmed.parse::<std::net::SocketAddr>() {
        return Some(normalize_ip(sock.ip()));
    }
    if let Some(stripped) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        && let Ok(ip) = stripped.parse::<IpAddr>()
    {
        return Some(normalize_ip(ip));
    }
    None
}

fn parse_rfc7239_forwarded(header_val: &str) -> Vec<IpAddr> {
    let mut ips = Vec::new();
    for entry in header_val.split(',') {
        for param in entry.split(';') {
            let param = param.trim();
            if let Some((k, v)) = param.split_once('=')
                && k.trim().eq_ignore_ascii_case("for")
                && let Some(ip) = parse_valid_ip(v)
            {
                ips.push(ip);
            }
        }
    }
    ips
}

fn select_rightmost_ip<I, F>(rev_ips: I, trusted: &[IpMatcher], accept_ip: F) -> Option<IpAddr>
where
    I: Iterator<Item = IpAddr>,
    F: Fn(IpAddr) -> bool,
{
    let mut fallback_ip = None;
    for ip in rev_ips {
        if !accept_ip(ip) {
            continue;
        }
        let is_proxy =
            if trusted.is_empty() { is_private_ip(ip) } else { trusted.iter().any(|m| m.matches_as_hop(ip)) || is_private_ip(ip) };
        if !is_proxy {
            return Some(ip);
        }
        if fallback_ip.is_none() {
            fallback_ip = Some(ip);
        }
    }
    fallback_ip
}

fn retrieve_forwarded_ip<F>(header_val: &str, trusted: &[IpMatcher], accept_ip: F) -> Option<IpAddr>
where
    F: Fn(IpAddr) -> bool,
{
    // Reverse order (right-to-left): reverse proxies append the real client IP on the right,
    // whereas attackers can only prepend spoofed IPs on the left.
    let ips = header_val.rsplit(',').filter_map(parse_valid_ip);
    select_rightmost_ip(ips, trusted, accept_ip)
}

pub(crate) fn extract_client_ip_from_parts(headers: &HeaderMap, extensions: &Extensions) -> String {
    let peer_ip = extensions.get::<ConnectInfo<std::net::SocketAddr>>().map(|ConnectInfo(addr)| normalize_ip(addr.ip()));

    let trusted = TRUSTED_PROXIES.read().unwrap_or_else(|p| p.into_inner());
    let peer_is_trusted = if trusted.is_empty() { true } else { peer_ip.is_some_and(|p| trusted.iter().any(|m| m.matches(p))) };

    if !peer_is_trusted {
        return peer_ip.map(|ip| ip.to_string()).unwrap_or_default();
    }

    let peer_is_loopback = peer_ip.is_some_and(is_loopback_ip);
    let accept_header_ip = |ip: IpAddr| -> bool {
        // Never let a remote (non-loopback) peer spoof loopback (127.0.0.1 / ::1) via headers.
        !(is_loopback_ip(ip) && !peer_is_loopback)
    };

    let is_proxy_hop = |ip: IpAddr| -> bool {
        if trusted.is_empty() { is_private_ip(ip) } else { trusted.iter().any(|m| m.matches_as_hop(ip)) || is_private_ip(ip) }
    };
    let mut fallback_private_ip: Option<IpAddr> = None;

    // 1. Edge / CDN single-IP headers (validated as genuine IpAddr)
    for header in ["cf-connecting-ip", "fastly-client-ip", "true-client-ip"] {
        if let Some(raw) = headers.get(header).and_then(|v| v.to_str().ok())
            && let Some(ip) = parse_valid_ip(raw)
            && accept_header_ip(ip)
        {
            if !is_proxy_hop(ip) {
                return ip.to_string();
            }
            if fallback_private_ip.is_none() {
                fallback_private_ip = Some(ip);
            }
        }
    }

    // 1b. X-Real-IP: return immediately if public; if it is a private/trusted proxy hop
    // (e.g., an intermediate proxy's `$remote_addr`), keep it as fallback and inspect forwarded chains first.
    if let Some(raw) = headers.get("x-real-ip").and_then(|v| v.to_str().ok())
        && let Some(ip) = parse_valid_ip(raw)
        && accept_header_ip(ip)
    {
        if !is_proxy_hop(ip) {
            return ip.to_string();
        }
        if fallback_private_ip.is_none() {
            fallback_private_ip = Some(ip);
        }
    }

    let join_header_values = |header_name: &str| -> Option<String> {
        let vals: Vec<&str> =
            headers.get_all(header_name).iter().filter_map(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty()).collect();
        if vals.is_empty() { None } else { Some(vals.join(", ")) }
    };

    // 2. X-Original-Forwarded-For & X-Forwarded-For (combine all header instances & scan right-to-left)
    for header in ["x-original-forwarded-for", "x-forwarded-for"] {
        if let Some(raw) = join_header_values(header)
            && let Some(ip) = retrieve_forwarded_ip(&raw, &trusted, accept_header_ip)
        {
            if !is_proxy_hop(ip) {
                return ip.to_string();
            }
            if fallback_private_ip.is_none() {
                fallback_private_ip = Some(ip);
            }
        }
    }

    // 3. RFC 7239 Forwarded header (`for=...`, right-to-left)
    if let Some(raw) = join_header_values("forwarded") {
        let ips = parse_rfc7239_forwarded(&raw);
        if let Some(ip) = select_rightmost_ip(ips.into_iter().rev(), &trusted, accept_header_ip) {
            if !is_proxy_hop(ip) {
                return ip.to_string();
            }
            if fallback_private_ip.is_none() {
                fallback_private_ip = Some(ip);
            }
        }
    }

    // 4. Legacy forwarded headers (right-to-left)
    for header in ["x-forwarded", "forwarded-for"] {
        if let Some(raw) = join_header_values(header)
            && let Some(ip) = retrieve_forwarded_ip(&raw, &trusted, accept_header_ip)
        {
            if !is_proxy_hop(ip) {
                return ip.to_string();
            }
            if fallback_private_ip.is_none() {
                fallback_private_ip = Some(ip);
            }
        }
    }

    // 5. X-Client-IP (lowest header priority, strictly validated as IpAddr)
    if let Some(raw) = headers.get("x-client-ip").and_then(|v| v.to_str().ok())
        && let Some(ip) = parse_valid_ip(raw)
        && accept_header_ip(ip)
    {
        if !is_proxy_hop(ip) {
            return ip.to_string();
        }
        if fallback_private_ip.is_none() {
            fallback_private_ip = Some(ip);
        }
    }

    // 6. Private forwarded IP fallback (for genuine internal LAN/VPN callers), then direct TCP peer
    if let Some(ip) = fallback_private_ip {
        return ip.to_string();
    }
    peer_ip.map(|ip| ip.to_string()).unwrap_or_default()
}

impl FuseRContext {
    pub fn client_ip(&self) -> String {
        extract_client_ip_from_parts(self.req.headers(), self.req.extensions())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::Request;

    #[test]
    fn test_client_ip_right_to_left_and_anti_loopback_spoof() {
        set_trusted_proxies(vec![]);
        // Attacker prepends spoofed 1.2.3.4, proxy appends real 203.0.113.50, internal LB appends 10.0.0.1
        let mut req =
            Request::builder().uri("/test").header("x-forwarded-for", "1.2.3.4, 203.0.113.50, 10.0.0.1").body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo("10.0.0.5:4321".parse::<std::net::SocketAddr>().unwrap()));
        let ctx = FuseRContext::new(req);
        assert_eq!(ctx.client_ip(), "203.0.113.50");

        // Remote attacker tries to spoof 127.0.0.1 via X-Client-IP -> must be rejected and fall back to peer IP
        let mut req2 = Request::builder().uri("/private/shutdown").header("x-client-ip", "127.0.0.1").body(Body::empty()).unwrap();
        req2.extensions_mut().insert(ConnectInfo("198.51.100.10:5555".parse::<std::net::SocketAddr>().unwrap()));
        let ctx2 = FuseRContext::new(req2);
        assert_eq!(ctx2.client_ip(), "198.51.100.10");

        // Invalid non-IP string in X-Client-IP -> rejected
        let mut req3 = Request::builder().uri("/test").header("x-client-ip", "' OR 1=1 --").body(Body::empty()).unwrap();
        req3.extensions_mut().insert(ConnectInfo("198.51.100.11:5555".parse::<std::net::SocketAddr>().unwrap()));
        let ctx3 = FuseRContext::new(req3);
        assert_eq!(ctx3.client_ip(), "198.51.100.11");

        // Actual local loopback caller -> still returns 127.0.0.1
        let mut req4 = Request::builder().uri("/private/shutdown").body(Body::empty()).unwrap();
        req4.extensions_mut().insert(ConnectInfo("127.0.0.1:5555".parse::<std::net::SocketAddr>().unwrap()));
        let ctx4 = FuseRContext::new(req4);
        assert_eq!(ctx4.client_ip(), "127.0.0.1");

        // RFC 7239 Forwarded header
        let mut req5 = Request::builder()
            .uri("/test")
            .header("forwarded", "for=1.2.3.4, for=\"203.0.113.99:443\";proto=https, for=10.0.0.2")
            .body(Body::empty())
            .unwrap();
        req5.extensions_mut().insert(ConnectInfo("10.0.0.5:4321".parse::<std::net::SocketAddr>().unwrap()));
        let ctx5 = FuseRContext::new(req5);
        assert_eq!(ctx5.client_ip(), "203.0.113.99");
        // Multiple X-Forwarded-For header lines must be combined in order (RFC 9110) before right-to-left scan
        let mut req6 = Request::builder()
            .uri("/test")
            .header("x-forwarded-for", "1.2.3.4")
            .header("x-forwarded-for", "203.0.113.88, 10.0.0.2")
            .body(Body::empty())
            .unwrap();
        req6.extensions_mut().insert(ConnectInfo("10.0.0.5:4321".parse::<std::net::SocketAddr>().unwrap()));
        let ctx6 = FuseRContext::new(req6);
        assert_eq!(ctx6.client_ip(), "203.0.113.88");
    }

    #[test]
    fn test_wildcard_trusted_proxies_parsing_and_matching() {
        // Exact, prefix wildcards, and allow-all "*"
        let exact = IpMatcher::parse("127.0.0.1").unwrap();
        assert!(exact.matches("127.0.0.1".parse().unwrap()));
        assert!(!exact.matches("127.0.0.2".parse().unwrap()));

        let two_octet = IpMatcher::parse("10.0.*").unwrap();
        assert!(two_octet.matches("10.0.10.9".parse().unwrap()));
        assert!(two_octet.matches("::ffff:10.0.10.9".parse().unwrap()));
        assert!(!two_octet.matches("10.1.0.1".parse().unwrap()));

        let one_octet = IpMatcher::parse("10.*").unwrap();
        assert!(one_octet.matches("10.255.0.1".parse().unwrap()));
        assert!(!one_octet.matches("11.0.0.1".parse().unwrap()));

        let three_octet = IpMatcher::parse("192.168.1.*").unwrap();
        assert!(three_octet.matches("192.168.1.42".parse().unwrap()));
        assert!(!three_octet.matches("192.168.2.42".parse().unwrap()));

        let any = IpMatcher::parse("*").unwrap();
        assert!(any.matches("203.0.113.5".parse().unwrap()));
        assert!(!any.matches_as_hop("203.0.113.5".parse().unwrap()));

        // Existing CIDR syntax still works
        let cidr = IpMatcher::parse("172.16.0.0/12").unwrap();
        assert!(cidr.matches("172.18.0.5".parse().unwrap()));
        assert!(!cidr.matches("172.32.0.1".parse().unwrap()));

        // Malformed wildcards rejected
        assert!(IpMatcher::parse("10.*.1.2").is_none());
        assert!(IpMatcher::parse("10.999.*").is_none());
        assert!(IpMatcher::parse("1.2.3.4.*").is_none());
        assert!(IpMatcher::parse("abc.*").is_none());
        assert!(IpMatcher::parse("").is_none());

        // End-to-end check with wildcard TRUSTED_PROXIES = ["127.0.0.1", "10.0.*"]
        set_trusted_proxies(vec!["127.0.0.1".to_string(), "10.0.*".to_string()]);
        let mut trusted_req = Request::builder().uri("/test").header("cf-connecting-ip", "198.51.100.77").body(Body::empty()).unwrap();
        trusted_req.extensions_mut().insert(ConnectInfo("10.0.10.9:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(trusted_req).client_ip(), "198.51.100.77");

        // Untrusted peer 10.1.0.9 must NOT honor cf-connecting-ip
        let mut untrusted_req = Request::builder().uri("/test").header("cf-connecting-ip", "198.51.100.77").body(Body::empty()).unwrap();
        untrusted_req.extensions_mut().insert(ConnectInfo("10.1.0.9:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(untrusted_req).client_ip(), "10.1.0.9");

        // "*" trusts peer but still extracts rightmost public IP from XFF (not classifying public IP as proxy)
        set_trusted_proxies(vec!["*".to_string()]);
        let mut any_req =
            Request::builder().uri("/test").header("x-forwarded-for", "1.2.3.4, 203.0.113.50, 10.0.0.1").body(Body::empty()).unwrap();
        any_req.extensions_mut().insert(ConnectInfo("198.51.100.2:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(any_req).client_ip(), "203.0.113.50");

        // Reset global trusted proxies so other tests see default state
        set_trusted_proxies(vec![]);
    }

    #[test]
    fn test_private_x_real_ip_falls_through_to_public_forwarded_ip() {
        set_trusted_proxies(vec!["127.0.0.1".to_string(), "172.18.*".to_string(), "10.1.*".to_string()]);

        // Multi-hop Nginx sets X-Real-IP to internal proxy (10.1.0.10) while X-Forwarded-For holds the public client IP
        let mut req1 = Request::builder()
            .uri("/oauth/google/callback")
            .header("x-real-ip", "10.1.0.10")
            .header("x-forwarded-for", "103.244.205.130, 10.1.0.10")
            .body(Body::empty())
            .unwrap();
        req1.extensions_mut().insert(ConnectInfo("172.18.0.1:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(req1).client_ip(), "103.244.205.130");

        // X-Real-IP and X-Forwarded-For hold internal ingress IP while X-Original-Forwarded-For holds public client IP
        let mut req2 = Request::builder()
            .uri("/oauth/google/callback")
            .header("x-real-ip", "10.81.0.125")
            .header("x-forwarded-for", "10.81.0.125")
            .header("x-original-forwarded-for", "103.244.205.130")
            .body(Body::empty())
            .unwrap();
        req2.extensions_mut().insert(ConnectInfo("10.1.0.10:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(req2).client_ip(), "103.244.205.130");

        // Public X-Real-IP still wins immediately over X-Forwarded-For
        let mut req3 = Request::builder()
            .uri("/oauth/google/callback")
            .header("x-real-ip", "203.0.113.44")
            .header("x-forwarded-for", "1.2.3.4")
            .body(Body::empty())
            .unwrap();
        req3.extensions_mut().insert(ConnectInfo("172.18.0.1:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(req3).client_ip(), "203.0.113.44");

        // Pure internal LAN/VPN client with no public IP falls back to X-Real-IP
        let mut req4 = Request::builder()
            .uri("/oauth/google/callback")
            .header("x-real-ip", "10.50.0.5")
            .header("x-forwarded-for", "10.50.0.5")
            .body(Body::empty())
            .unwrap();
        req4.extensions_mut().insert(ConnectInfo("172.18.0.1:4321".parse::<std::net::SocketAddr>().unwrap()));
        assert_eq!(FuseRContext::new(req4).client_ip(), "10.50.0.5");

        set_trusted_proxies(vec![]);
    }
}
