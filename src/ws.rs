//! Pure-Rust `#![no_std]` RFC 3174 SHA-1, Base64, and RFC 6455 WebSocket frame codec.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

/// WebSocket handshake magic GUID defined by RFC 6455 Section 1.3.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Computes a 20-byte SHA-1 digest per RFC 3174.
///
/// # Examples
///
/// ```
/// use gprint::ws::sha1;
///
/// let digest = sha1(b"abc");
/// assert_eq!(
///     digest,
///     [
///         0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e,
///         0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c, 0x9c, 0xd0, 0xd8, 0x9d,
///     ]
/// );
/// ```
pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in padded.chunks_exact(64) {
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let base = i * 4;
            *word = u32::from_be_bytes([
                chunk[base],
                chunk[base + 1],
                chunk[base + 2],
                chunk[base + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };

            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Encodes arbitrary bytes into standard Base64 with `=` padding.
///
/// # Examples
///
/// ```
/// use gprint::ws::base64_encode;
///
/// assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
/// assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
/// ```
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Computes the `Sec-WebSocket-Accept` response header value for a client key.
///
/// # Examples
///
/// ```
/// use gprint::ws::compute_accept_key;
///
/// let accept = compute_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
/// assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
/// ```
pub fn compute_accept_key(client_key: &str) -> String {
    let trimmed = client_key.trim();
    let mut combined = String::with_capacity(trimmed.len() + WS_GUID.len());
    combined.push_str(trimmed);
    combined.push_str(WS_GUID);
    let digest = sha1(combined.as_bytes());
    base64_encode(&digest)
}

/// RFC 6455 WebSocket frame opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WsOpcode {
    Continuation = 0x0,
    Text = 0x1,
    Binary = 0x2,
    Close = 0x8,
    Ping = 0x9,
    Pong = 0xA,
}

impl WsOpcode {
    fn from_u8(val: u8) -> Result<Self, WsError> {
        match val {
            0x0 => Ok(Self::Continuation),
            0x1 => Ok(Self::Text),
            0x2 => Ok(Self::Binary),
            0x8 => Ok(Self::Close),
            0x9 => Ok(Self::Ping),
            0xA => Ok(Self::Pong),
            other => Err(WsError::InvalidOpcode(other)),
        }
    }
}

/// Decoded RFC 6455 WebSocket frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsFrame {
    pub fin: bool,
    pub opcode: WsOpcode,
    pub payload: Vec<u8>,
}

/// Errors produced when decoding an invalid WebSocket frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsError {
    InvalidOpcode(u8),
    ReservedBitsSet,
    PayloadTooLarge,
}

impl WsError {
    /// Returns the RFC 6455 Section 7.4.1 status code to send in the `Close` frame.
    ///
    /// # Examples
    ///
    /// ```
    /// use gprint::ws::WsError;
    ///
    /// assert_eq!(WsError::PayloadTooLarge.close_code(), 1009);
    /// assert_eq!(WsError::ReservedBitsSet.close_code(), 1002);
    /// ```
    pub fn close_code(&self) -> u16 {
        match self {
            Self::PayloadTooLarge => 1009,
            Self::InvalidOpcode(_) | Self::ReservedBitsSet => 1002,
        }
    }
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOpcode(op) => write!(f, "invalid websocket opcode: 0x{op:02x}"),
            Self::ReservedBitsSet => write!(f, "reserved websocket header bits must be zero"),
            Self::PayloadTooLarge => write!(f, "websocket payload length exceeds the bridge limit"),
        }
    }
}

/// Encodes a single `FIN=1` RFC 6455 WebSocket frame, optionally masked.
///
/// Supports 7-bit (`<= 125`), 16-bit (`<= 65535`), and 64-bit extended lengths.
///
/// # Examples
///
/// Text frame:
/// ```
/// use gprint::ws::{decode_frame, encode_frame, WsOpcode};
///
/// let bytes = encode_frame(WsOpcode::Text, b"hello", None);
/// let (frame, consumed) = decode_frame(&bytes).unwrap().unwrap();
/// assert_eq!(consumed, bytes.len());
/// assert_eq!(frame.opcode, WsOpcode::Text);
/// assert_eq!(frame.payload, b"hello");
/// ```
///
/// Binary and masked frames:
/// ```
/// use gprint::ws::{decode_frame, encode_frame, WsOpcode};
///
/// let mask = [0x12, 0x34, 0x56, 0x78];
/// let bytes = encode_frame(WsOpcode::Binary, &[1, 2, 3, 4], Some(mask));
/// assert_eq!(bytes[1] & 0x80, 0x80);
/// let (frame, _) = decode_frame(&bytes).unwrap().unwrap();
/// assert_eq!(frame.opcode, WsOpcode::Binary);
/// assert_eq!(frame.payload, vec![1, 2, 3, 4]);
/// ```
///
/// 16-bit extended-length frame:
/// ```
/// use gprint::ws::{decode_frame, encode_frame, WsOpcode};
///
/// let big = vec![0xAB; 300];
/// let bytes = encode_frame(WsOpcode::Binary, &big, None);
/// assert_eq!(bytes[1] & 0x7F, 126);
/// let (frame, consumed) = decode_frame(&bytes).unwrap().unwrap();
/// assert_eq!(consumed, bytes.len());
/// assert_eq!(frame.payload, big);
/// ```
pub fn encode_frame(opcode: WsOpcode, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let len = payload.len();
    let header_len =
        2 + if len <= 125 {
            0
        } else if len <= u16::MAX as usize {
            2
        } else {
            8
        } + if mask.is_some() { 4 } else { 0 };

    let mut out = Vec::with_capacity(header_len + len);
    out.push(0x80 | (opcode as u8));

    let mask_bit = if mask.is_some() { 0x80 } else { 0x00 };
    if len <= 125 {
        out.push(mask_bit | (len as u8));
    } else if len <= u16::MAX as usize {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if let Some(m) = mask {
        out.extend_from_slice(&m);
        for (i, &byte) in payload.iter().enumerate() {
            out.push(byte ^ m[i % 4]);
        }
    } else {
        out.extend_from_slice(payload);
    }

    out
}

/// Largest WebSocket payload the bridge accepts from a browser, in bytes.
///
/// The bridge decodes each frame only after it has buffered the whole frame, so
/// this limit bounds the memory one client can claim. ESP32-C6 builds share a
/// 128 KiB heap with the Wi-Fi driver, and a frame header may claim up to
/// 2^63 bytes. GSlicer sends uploads in 16 KiB chunks plus a two-byte channel
/// ID. The limit leaves room for that and for clients with slightly larger
/// chunks.
pub const MAX_CLIENT_PAYLOAD: usize = 24 * 1024;

/// Decodes one frame like [`decode_frame`], rejecting payloads over `max_payload` bytes.
///
/// The length check uses the frame header, so an oversized frame is rejected
/// before its payload arrives. The caller should then send a `Close` frame with
/// [`WsError::close_code`] and drop the connection. Retrying would read the
/// same bytes again.
///
/// # Examples
///
/// ```
/// use gprint::ws::{decode_frame_limited, encode_frame, WsError, WsOpcode};
///
/// let frame = encode_frame(WsOpcode::Binary, &[0u8; 300], Some([1, 2, 3, 4]));
/// assert!(decode_frame_limited(&frame, 300).unwrap().is_some());
///
/// // Only the four header bytes are needed to reject the frame.
/// assert_eq!(decode_frame_limited(&frame[..4], 299), Err(WsError::PayloadTooLarge));
/// ```
pub fn decode_frame_limited(
    buf: &[u8],
    max_payload: usize,
) -> Result<Option<(WsFrame, usize)>, WsError> {
    decode_frame_inner(buf, max_payload)
}

/// Decodes a single RFC 6455 WebSocket frame from `buf`.
///
/// Returns `Ok(None)` when `buf` does not yet contain a complete frame, or
/// `Ok(Some((frame, bytes_consumed)))` on success. Masked payloads are unmasked.
///
/// # Examples
///
/// ```
/// use gprint::ws::{decode_frame, encode_frame, WsOpcode};
///
/// let encoded = encode_frame(WsOpcode::Text, b"ping", Some([9, 8, 7, 6]));
/// assert!(decode_frame(&encoded[..3]).unwrap().is_none());
/// let (frame, consumed) = decode_frame(&encoded).unwrap().unwrap();
/// assert_eq!(consumed, encoded.len());
/// assert!(frame.fin);
/// assert_eq!(frame.payload, b"ping");
/// ```
pub fn decode_frame(buf: &[u8]) -> Result<Option<(WsFrame, usize)>, WsError> {
    decode_frame_inner(buf, usize::MAX)
}

fn decode_frame_inner(buf: &[u8], max_payload: usize) -> Result<Option<(WsFrame, usize)>, WsError> {
    if buf.len() < 2 {
        return Ok(None);
    }

    let b0 = buf[0];
    let b1 = buf[1];
    if (b0 & 0x70) != 0 {
        return Err(WsError::ReservedBitsSet);
    }

    let fin = (b0 & 0x80) != 0;
    let opcode = WsOpcode::from_u8(b0 & 0x0F)?;
    let masked = (b1 & 0x80) != 0;
    let len_code = b1 & 0x7F;

    let (payload_len, mut offset) = match len_code {
        0..=125 => (len_code as usize, 2usize),
        126 => {
            if buf.len() < 4 {
                return Ok(None);
            }
            (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4usize)
        }
        _ => {
            if buf.len() < 10 {
                return Ok(None);
            }
            let len64 = u64::from_be_bytes([
                buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], buf[8], buf[9],
            ]);
            // RFC 6455 forbids setting the most significant bit of a 64-bit length.
            if (len64 >> 63) != 0 {
                return Err(WsError::PayloadTooLarge);
            }
            let len = usize::try_from(len64).map_err(|_| WsError::PayloadTooLarge)?;
            (len, 10usize)
        }
    };

    if payload_len > max_payload {
        return Err(WsError::PayloadTooLarge);
    }

    let mask_key = if masked {
        if buf.len() < offset + 4 {
            return Ok(None);
        }
        let key = [
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ];
        offset += 4;
        Some(key)
    } else {
        None
    };

    let end = offset
        .checked_add(payload_len)
        .ok_or(WsError::PayloadTooLarge)?;
    if buf.len() < end {
        return Ok(None);
    }

    let raw_payload = &buf[offset..end];
    let payload = if let Some(key) = mask_key {
        let mut unmasked = vec![0u8; payload_len];
        for (i, &byte) in raw_payload.iter().enumerate() {
            unmasked[i] = byte ^ key[i % 4];
        }
        unmasked
    } else {
        raw_payload.to_vec()
    };

    Ok(Some((
        WsFrame {
            fin,
            opcode,
            payload,
        },
        end,
    )))
}
