//! Minimal `#![no_std]` HTTP/1.1 request parser and response builders.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::ws::compute_accept_key;

/// Parsed HTTP/1.1 request head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub is_websocket_upgrade: bool,
    pub sec_websocket_key: Option<String>,
    pub content_length: usize,
    /// Byte offset immediately following the `\r\n\r\n` header terminator.
    pub header_end: usize,
}

/// Errors encountered while parsing an HTTP/1.1 request head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    InvalidUtf8,
    InvalidRequestLine,
    InvalidHeader,
    InvalidContentLength,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8 => write!(f, "HTTP request header is not valid UTF-8"),
            Self::InvalidRequestLine => write!(f, "malformed HTTP request line"),
            Self::InvalidHeader => write!(f, "malformed HTTP header line"),
            Self::InvalidContentLength => write!(f, "invalid Content-Length header"),
        }
    }
}

impl HttpRequest {
    /// Parses an HTTP/1.1 request head from `buf`, matching header names case-insensitively.
    ///
    /// Returns `Ok(None)` when the `\r\n\r\n` terminator is not yet present.
    ///
    /// # Examples
    ///
    /// ```
    /// use gprint::http::HttpRequest;
    ///
    /// let raw = b"GET /ws HTTP/1.1\r\nHost: localhost\r\nupgrade: WebSocket\r\nConnection: Upgrade\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
    /// let req = HttpRequest::parse(raw).unwrap().unwrap();
    /// assert_eq!(req.method, "GET");
    /// assert_eq!(req.path, "/ws");
    /// assert!(req.is_websocket_upgrade);
    /// assert_eq!(req.sec_websocket_key.as_deref(), Some("dGhlIHNhbXBsZSBub25jZQ=="));
    /// assert_eq!(req.content_length, 0);
    /// ```
    pub fn parse(buf: &[u8]) -> Result<Option<Self>, HttpError> {
        let Some(header_end) = find_header_end(buf) else {
            return Ok(None);
        };

        let head_str =
            core::str::from_utf8(&buf[..header_end - 4]).map_err(|_| HttpError::InvalidUtf8)?;
        let mut lines = head_str.split("\r\n");
        let request_line = lines.next().ok_or(HttpError::InvalidRequestLine)?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next().ok_or(HttpError::InvalidRequestLine)?;
        let path = parts.next().ok_or(HttpError::InvalidRequestLine)?;
        let _version = parts.next().ok_or(HttpError::InvalidRequestLine)?;

        let mut upgrade_ws = false;
        let mut connection_upgrade = false;
        let mut sec_websocket_key = None;
        let mut content_length = 0usize;

        for line in lines {
            if line.is_empty() {
                continue;
            }
            let Some((name, value)) = line.split_once(':') else {
                return Err(HttpError::InvalidHeader);
            };
            let name = name.trim();
            let value = value.trim();

            if name.eq_ignore_ascii_case("upgrade") {
                upgrade_ws = value.eq_ignore_ascii_case("websocket");
            } else if name.eq_ignore_ascii_case("connection") {
                connection_upgrade = contains_ascii_ignore_case(value, "upgrade");
            } else if name.eq_ignore_ascii_case("sec-websocket-key") {
                sec_websocket_key = Some(value.to_string());
            } else if name.eq_ignore_ascii_case("content-length") {
                content_length = value
                    .parse::<usize>()
                    .map_err(|_| HttpError::InvalidContentLength)?;
            }
        }

        let is_websocket_upgrade =
            upgrade_ws && (connection_upgrade || sec_websocket_key.is_some());

        Ok(Some(Self {
            method: method.to_string(),
            path: path.to_string(),
            is_websocket_upgrade,
            sec_websocket_key,
            content_length,
            header_end,
        }))
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|idx| idx + 4)
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Returns the MIME content-type string for a static asset path.
///
/// # Examples
///
/// ```
/// use gprint::http::mime_type_for_path;
///
/// assert_eq!(mime_type_for_path("/index.html"), "text/html; charset=utf-8");
/// assert_eq!(mime_type_for_path("/app.js?v=1"), "application/javascript; charset=utf-8");
/// assert_eq!(mime_type_for_path("/gslicer.wasm"), "application/wasm");
/// assert_eq!(mime_type_for_path("/unknown.bin"), "application/octet-stream");
/// ```
pub fn mime_type_for_path(path: &str) -> &'static str {
    let clean = path.split(['?', '#']).next().unwrap_or(path);
    let lower_ext = clean.rsplit('.').next().unwrap_or("");
    if lower_ext.eq_ignore_ascii_case("html") {
        "text/html; charset=utf-8"
    } else if lower_ext.eq_ignore_ascii_case("js") {
        "application/javascript; charset=utf-8"
    } else if lower_ext.eq_ignore_ascii_case("css") {
        "text/css; charset=utf-8"
    } else if lower_ext.eq_ignore_ascii_case("wasm") {
        "application/wasm"
    } else if lower_ext.eq_ignore_ascii_case("json") {
        "application/json; charset=utf-8"
    } else if lower_ext.eq_ignore_ascii_case("svg") {
        "image/svg+xml"
    } else if lower_ext.eq_ignore_ascii_case("ico") {
        "image/x-icon"
    } else {
        "application/octet-stream"
    }
}

/// Builds HTTP/1.1 response headers with `Content-Type`, `Content-Length`, and optional `Content-Encoding`.
///
/// # Examples
///
/// ```
/// use gprint::http::build_http_headers;
///
/// let hdr = build_http_headers(200, "OK", "application/wasm", 123, Some("gzip"));
/// let text = core::str::from_utf8(&hdr).unwrap();
/// assert!(text.contains("Content-Encoding: gzip\r\n"));
/// assert!(text.contains("Content-Length: 123\r\n"));
/// assert!(text.ends_with("\r\n\r\n"));
/// ```
pub fn build_http_headers(
    status: u16,
    reason: &str,
    content_type: &str,
    content_len: usize,
    content_encoding: Option<&str>,
) -> Vec<u8> {
    let mut header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {content_len}\r\n"
    );
    if let Some(enc) = content_encoding {
        header.push_str(&format!("Content-Encoding: {enc}\r\n"));
    }
    header.push_str("Connection: close\r\nCache-Control: no-cache\r\n\r\n");
    header.into_bytes()
}

/// Builds a complete HTTP/1.1 response with `Content-Type` and `Content-Length`.
///
/// # Examples
///
/// ```
/// use gprint::http::build_http_response;
///
/// let resp = build_http_response(200, "OK", "text/plain; charset=utf-8", b"hello");
/// let text = core::str::from_utf8(&resp).unwrap();
/// assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
/// assert!(text.contains("Content-Length: 5\r\n"));
/// assert!(text.ends_with("\r\n\r\nhello"));
/// ```
pub fn build_http_response(status: u16, reason: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = build_http_headers(status, reason, content_type, body.len(), None);
    out.extend_from_slice(body);
    out
}

/// Builds an HTTP/1.1 `101 Switching Protocols` WebSocket handshake response.
///
/// # Examples
///
/// ```
/// use gprint::http::build_ws_handshake_response;
///
/// let resp = build_ws_handshake_response("dGhlIHNhbXBsZSBub25jZQ==");
/// let text = core::str::from_utf8(&resp).unwrap();
/// assert!(text.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
/// assert!(text.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
/// ```
pub fn build_ws_handshake_response(sec_key: &str) -> Vec<u8> {
    let accept = compute_accept_key(sec_key);
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    )
    .into_bytes()
}
