// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Request targets: URL normalisation, DNS and the public-address check.

use super::*;

pub fn host_header(hostname: &str) -> String {
    match ipaddr::ip_address(hostname) {
        Ok((Ip::V6(_), _)) => format!("[{hostname}]"),
        _ => hostname.to_string(),
    }
}

/// Python's built-in "idna" codec on a host (IDNA 2003 for non-ASCII).
fn idna_encode(host: &str) -> Option<String> {
    if host.is_ascii() {
        let labels: Vec<&str> = host.split('.').collect();
        if labels[..labels.len() - 1].iter().any(|l| l.is_empty())
            || labels.iter().any(|l| l.len() >= 64)
        {
            return None;
        }
        return Some(host.to_string());
    }
    // shortcut: UTS 46 processing stands in for IDNA 2003 nameprep here; the
    // two differ for a few characters (such as ß), which only matters for a
    // non-ASCII host in a fetched URL.
    // Port nameprep if a fetched non-ASCII host resolves differently from
    // Python.
    idna::domain_to_ascii(host).ok()
}

/// `_normalise_url`: (normalised URL, hostname, port).
pub fn normalise_url(url: &str) -> Result<(String, String, u16), String> {
    if url.is_empty() {
        return Err("refusing empty URL".into());
    }
    if url.contains('\\') || url.chars().any(|c| (c as u32) < 32 || c as u32 == 127) {
        return Err(format!("refusing malformed URL: {url}"));
    }
    let parts = pyurl::urlsplit(url).map_err(|_| format!("refusing malformed URL: {url}"))?;
    if parts.scheme.to_lowercase() != "https" {
        return Err(format!("refusing non-https URL: {url}"));
    }
    if parts.username().is_some() || parts.password().is_some() {
        return Err(format!("refusing URL with userinfo: {url}"));
    }
    let port = parts
        .port()
        .map_err(|_| format!("refusing invalid port in URL: {url}"))?;
    let port = match port {
        None | Some(0) => 443,
        Some(p) => p,
    };
    if port != 443 {
        return Err(format!("refusing non-default HTTPS port: {url}"));
    }
    let raw = parts.hostname().unwrap_or_default();
    if raw.is_empty() || raw.contains('%') {
        return Err(format!("refusing invalid host: {url}"));
    }
    let hostname = match ipaddr::ip_address(&raw) {
        Ok((ip, scope)) => ipaddr::ip_str(ip, scope.as_deref()),
        Err(_) => idna_encode(raw.trim_end_matches('.'))
            .ok_or_else(|| format!("refusing invalid host: {url}"))?
            .to_lowercase(),
    };
    if hostname.is_empty() || hostname == "localhost" || hostname.ends_with(".local") {
        return Err(format!("refusing local host: {url}"));
    }
    let path = if parts.path.is_empty() {
        "/"
    } else {
        parts.path.as_str()
    };
    let normalised = pyurl::urlunsplit(
        "https",
        &host_header(&hostname),
        path,
        parts.query_str(),
        "",
    );
    Ok((normalised, hostname, port as u16))
}

/// System DNS, as `socket.getaddrinfo` sees it.
pub fn default_resolver(hostname: &str, port: u16) -> Result<Vec<String>, String> {
    use std::net::ToSocketAddrs;
    let addrs = (hostname, port)
        .to_socket_addrs()
        .map_err(|e| getaddrinfo_error(&e, cfg!(windows)))?;
    Ok(addrs.map(|a| a.ip().to_string()).collect())
}

/// `str(socket.gaierror)`: Windows reports only the code.
pub(super) fn getaddrinfo_error(e: &std::io::Error, windows: bool) -> String {
    match e.raw_os_error() {
        Some(code) if windows => format!("[Errno {code}] getaddrinfo failed"),
        _ => e.to_string(),
    }
}

fn is_global_route(ip: Ip) -> bool {
    match ip {
        Ip::V4(v) => ipaddr::v4_is_global(v),
        Ip::V6(v) => {
            // 6to4, Teredo and local-use NAT64 are refused whatever they
            // embed; `ipaddress` already counts all 3 as non-global.
            if !ipaddr::v6_is_global(v)
                || ipaddr::sixtofour(v).is_some()
                || ipaddr::is_teredo(v)
                || (v >> 80) == 0x0064_ff9b_0001
            {
                return false;
            }
            if let Some(mapped) = ipaddr::ipv4_mapped(v) {
                return ipaddr::v4_is_global(mapped);
            }
            if (v >> 32) == 0x0064_ff9b_0000_0000_0000_0000 {
                return ipaddr::v4_is_global(v as u32);
            }
            // 2000::/3 is the only global unicast space; `ipaddress` also
            // passes site-local, IPv4-compatible and multicast addresses.
            v >> 125 == 1
        }
    }
}

pub fn validated_target(url: &str, resolver: &Resolver) -> Result<Target, String> {
    let (normalised, hostname, port) = normalise_url(url)?;
    let answers = resolver(&hostname, port)
        .map_err(|e| format!("DNS resolution failed for {hostname}: {e}"))?;
    if answers.is_empty() {
        return Err(format!("DNS returned no addresses for {hostname}"));
    }
    let mut validated: Vec<String> = Vec::new();
    for text in answers {
        if text.contains('%') {
            return Err(format!(
                "DNS returned scoped address for {hostname}: {text}"
            ));
        }
        let (ip, _) = ipaddr::ip_address(&text)
            .map_err(|_| format!("DNS returned invalid address for {hostname}: {text}"))?;
        if !is_global_route(ip) {
            return Err(format!(
                "DNS returned non-global address for {hostname}: {text}"
            ));
        }
        let canonical = ipaddr::ip_str(ip, None);
        if !validated.contains(&canonical) {
            validated.push(canonical);
        }
    }
    Ok(Target {
        url: normalised,
        hostname,
        connect_ips: validated,
        port,
    })
}
