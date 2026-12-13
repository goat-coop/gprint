//! `#![no_std]` tunnel endpoint parser and RFC 6455 client WebSocket upgrade helpers.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::ws::compute_accept_key;

/// Parsed remote `gyard` WebSocket bridge endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelEndpoint {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl TunnelEndpoint {
    /// Parses a tunnel base URL (`https://`, `wss://`, `http://`, or `ws://`) and
    /// unit code into host, port, TLS mode, and `/ws/bridge/<UNIT_CODE>` path.
    ///
    /// # Examples
    ///
    /// ```
    /// use gprint::tunnel::TunnelEndpoint;
    ///
    /// let ep = TunnelEndpoint::parse("https://goat.coop/", "23456789abcdefgh", Some("192.168.1.40")).unwrap();
    /// assert!(ep.tls);
    /// assert_eq!(ep.host, "goat.coop");
    /// assert_eq!(ep.port, 443);
    /// assert_eq!(ep.path, "/ws/bridge/23456789ABCDEFGH?lan_ip=192.168.1.40");
    ///
    /// let local = TunnelEndpoint::parse("ws://127.0.0.1:8080", "23456789ABCDEFGH", None).unwrap();
    /// assert!(!local.tls);
    /// assert_eq!(local.host, "127.0.0.1");
    /// assert_eq!(local.port, 8080);
    /// assert_eq!(local.path, "/ws/bridge/23456789ABCDEFGH");
    /// ```
    pub fn parse(base_url: &str, unit_code: &str, lan_ip: Option<&str>) -> Result<Self, &'static str> {
        let trimmed = base_url.trim();
        let (tls, default_port, rest) = if let Some(r) = strip_prefix_ignore_case(trimmed, "https://") {
            (true, 443, r)
        } else if let Some(r) = strip_prefix_ignore_case(trimmed, "wss://") {
            (true, 443, r)
        } else if let Some(r) = strip_prefix_ignore_case(trimmed, "http://") {
            (false, 80, r)
        } else if let Some(r) = strip_prefix_ignore_case(trimmed, "ws://") {
            (false, 80, r)
        } else {
            return Err("tunnel URL must start with https://, wss://, http://, or ws://");
        };

        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err("tunnel URL is missing host");
        }

        let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
            if h.is_empty() {
                return Err("tunnel URL host cannot be empty");
            }
            let parsed = p.parse::<u16>().map_err(|_| "invalid tunnel port")?;
            if parsed == 0 {
                return Err("tunnel port must be non-zero");
            }
            (h, parsed)
        } else {
            (authority, default_port)
        };

        let code = unit_code.trim().to_ascii_uppercase();
        if code.is_empty() {
            return Err("unit code cannot be empty");
        }

        let mut path = format!("/ws/bridge/{code}");
        if let Some(ip) = lan_ip.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("?lan_ip=");
            path.push_str(ip);
        }

        Ok(Self {
            tls,
            host: host.to_string(),
            port,
            path,
        })
    }
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

/// Builds the HTTP/1.1 WebSocket upgrade request for `/ws/bridge/<UNIT_CODE>`.
///
/// # Examples
///
/// ```
/// use gprint::tunnel::{build_ws_client_request, TunnelEndpoint};
///
/// let ep = TunnelEndpoint::parse("https://goat.coop", "23456789ABCDEFGH", None).unwrap();
/// let raw = build_ws_client_request(&ep, "gyard_secret", "dGhlIHNhbXBsZSBub25jZQ==");
/// let text = core::str::from_utf8(&raw).unwrap();
/// assert!(text.starts_with("GET /ws/bridge/23456789ABCDEFGH HTTP/1.1\r\n"));
/// assert!(text.contains("Host: goat.coop\r\n"));
/// assert!(text.contains("Authorization: Bearer gyard_secret\r\n"));
/// assert!(text.contains("Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"));
/// ```
pub fn build_ws_client_request(endpoint: &TunnelEndpoint, secret: &str, sec_key: &str) -> Vec<u8> {
    let default_port = if endpoint.tls { 443 } else { 80 };
    let host_header = if endpoint.port == default_port {
        endpoint.host.clone()
    } else {
        format!("{}:{}", endpoint.host, endpoint.port)
    };
    format!(
        "GET {} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {sec_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Authorization: Bearer {secret}\r\n\r\n",
        endpoint.path
    )
    .into_bytes()
}

/// Validates an HTTP/1.1 `101 Switching Protocols` server response against `sec_key`.
///
/// Returns `Ok(None)` until the `\r\n\r\n` header terminator has been received.
///
/// # Examples
///
/// ```
/// use gprint::tunnel::validate_ws_upgrade_response;
///
/// let resp = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nsec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
/// let end = validate_ws_upgrade_response(resp, "dGhlIHNhbXBsZSBub25jZQ==").unwrap().unwrap();
/// assert_eq!(end, resp.len());
/// ```
pub fn validate_ws_upgrade_response(buf: &[u8], sec_key: &str) -> Result<Option<usize>, &'static str> {
    let Some(header_end) = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|idx| idx + 4)
    else {
        return Ok(None);
    };

    let head = core::str::from_utf8(&buf[..header_end - 4])
        .map_err(|_| "WebSocket upgrade response is not UTF-8")?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("missing HTTP status line")?;
    let mut status_parts = status_line.split_whitespace();
    let _version = status_parts.next().ok_or("malformed HTTP status line")?;
    let code = status_parts.next().ok_or("missing HTTP status code")?;
    if code != "101" {
        return Err("WebSocket upgrade rejected by server");
    }

    let expected_accept = compute_accept_key(sec_key);
    let mut accept_ok = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                accept_ok = value.trim() == expected_accept;
            }
        }
    }

    if !accept_ok {
        return Err("missing or mismatched Sec-WebSocket-Accept");
    }

    Ok(Some(header_end))
}
