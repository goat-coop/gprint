//! Pure-Rust `#![no_std]` RFC 6762 mDNS / DNS-SD responder codec.
//!
//! Parses incoming mDNS queries over UDP port 5353 and builds RFC 6762
//! announcements and responses for `<hostname>.local` (`A`), `_http._tcp.local`
//! (`PTR`), `_services._dns-sd._udp.local` (`PTR`), and the service instance
//! (`SRV` + `TXT`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Standard mDNS UDP port (RFC 6762).
pub const MDNS_PORT: u16 = 5353;

/// Standard mDNS IPv4 multicast group `224.0.0.251` (RFC 6762).
pub const MDNS_MULTICAST_IPV4: [u8; 4] = [224, 0, 0, 251];

/// Default TTL in seconds for mDNS resource records.
pub const DEFAULT_TTL_SECS: u32 = 120;

/// DNS record type `A` (IPv4 host address).
pub const QTYPE_A: u16 = 1;

/// DNS record type `PTR` (domain name pointer).
pub const QTYPE_PTR: u16 = 12;

/// DNS record type `TXT` (text strings).
pub const QTYPE_TXT: u16 = 16;

/// DNS record type `SRV` (service locator).
pub const QTYPE_SRV: u16 = 33;

/// DNS query type `ANY` / `ALL`.
pub const QTYPE_ANY: u16 = 255;

const CLASS_IN: u16 = 0x0001;
const CLASS_IN_CACHE_FLUSH: u16 = 0x8001;
const MAX_COMPRESSION_JUMPS: usize = 16;

/// Configuration describing the mDNS host and HTTP service advertised by the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MdnsServiceConfig<'a> {
    /// Hostname without `.local` suffix (e.g. `"gprint"` for `gprint.local`).
    pub hostname: &'a str,
    /// Human-readable DNS-SD instance name (e.g. `"GPrint"`).
    pub instance_name: &'a str,
    /// Assigned IPv4 address advertised in `A` records.
    pub ipv4: [u8; 4],
    /// HTTP server TCP port advertised in `SRV` records (typically `80`).
    pub http_port: u16,
    /// Resource record TTL in seconds (typically `120`).
    pub ttl_secs: u32,
}

/// Decoded DNS question from an mDNS query packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsQuestion {
    /// Lowercased dotted domain name without trailing dot.
    pub qname: String,
    /// DNS question type (`QTYPE_A`, `QTYPE_PTR`, etc.).
    pub qtype: u16,
    /// `true` when the client set the RFC 6762 QU (unicast response) bit.
    pub unicast_response: bool,
}

/// Parses DNS questions from an incoming UDP mDNS query packet.
///
/// Returns an empty vector when `packet` is truncated, malformed, or is an mDNS
/// response (`QR` bit set). Domain names are lowercased and pointer-compressed
/// labels are safely decompressed with a jump limit.
///
/// # Examples
///
/// ```
/// use gprint::mdns::{parse_query_questions, QTYPE_A};
///
/// // Minimal mDNS query for "gprint.local" A IN (QU=0).
/// let pkt = [
///     0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
///     6, b'g', b'p', b'r', b'i', b'n', b't',
///     5, b'l', b'o', b'c', b'a', b'l', 0x00,
///     0x00, 0x01, 0x00, 0x01,
/// ];
/// let qs = parse_query_questions(&pkt);
/// assert_eq!(qs.len(), 1);
/// assert_eq!(qs[0].qname, "gprint.local");
/// assert_eq!(qs[0].qtype, QTYPE_A);
/// assert!(!qs[0].unicast_response);
/// ```
pub fn parse_query_questions(packet: &[u8]) -> Vec<MdnsQuestion> {
    if packet.len() < 12 {
        return Vec::new();
    }

    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    // Ignore responses (QR=1); only handle queries (QR=0).
    if (flags & 0x8000) != 0 {
        return Vec::new();
    }

    let qdcount = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    let mut offset = 12usize;
    let mut out = Vec::with_capacity(qdcount.min(8));

    for _ in 0..qdcount {
        let Some((qname, next_offset)) = decode_name(packet, offset) else {
            break;
        };
        if next_offset + 4 > packet.len() {
            break;
        }
        let qtype = u16::from_be_bytes([packet[next_offset], packet[next_offset + 1]]);
        let qclass = u16::from_be_bytes([packet[next_offset + 2], packet[next_offset + 3]]);
        let unicast_response = (qclass & 0x8000) != 0;
        let class_only = qclass & 0x7FFF;

        // Accept IN (1) or ANY (255).
        if class_only == CLASS_IN || class_only == QTYPE_ANY {
            out.push(MdnsQuestion {
                qname,
                qtype,
                unicast_response,
            });
        }
        offset = next_offset + 4;
    }

    out
}

/// Builds an RFC 6762 unsolicited multicast announcement advertising the host
/// `A` record and `_http._tcp.local` DNS-SD service records (`PTR`, `SRV`, `TXT`).
///
/// # Examples
///
/// ```
/// use gprint::mdns::{build_announcement, MdnsServiceConfig, DEFAULT_TTL_SECS};
///
/// let cfg = MdnsServiceConfig {
///     hostname: "gprint",
///     instance_name: "GPrint",
///     ipv4: [192, 168, 1, 77],
///     http_port: 80,
///     ttl_secs: DEFAULT_TTL_SECS,
/// };
/// let pkt = build_announcement(&cfg);
/// assert_eq!(&pkt[2..4], &[0x84, 0x00]); // QR=1, AA=1
/// assert_eq!(u16::from_be_bytes([pkt[6], pkt[7]]), 5); // 5 answer records
/// ```
pub fn build_announcement(cfg: &MdnsServiceConfig<'_>) -> Vec<u8> {
    let host_fqdn = host_fqdn(cfg.hostname);
    let instance = instance_name_or_default(cfg.instance_name);
    let instance_fqdn = format!("{instance}._http._tcp.local");

    let mut pkt = Vec::with_capacity(256);
    write_header(&mut pkt, 5, 0);
    append_meta_ptr(&mut pkt, cfg.ttl_secs);
    append_http_ptr(&mut pkt, &instance_fqdn, cfg.ttl_secs);
    append_srv(
        &mut pkt,
        &instance_fqdn,
        &host_fqdn,
        cfg.http_port,
        cfg.ttl_secs,
    );
    append_txt(&mut pkt, &instance_fqdn, cfg.ttl_secs);
    append_a(&mut pkt, &host_fqdn, cfg.ipv4, cfg.ttl_secs);
    pkt
}

/// Evaluates an incoming mDNS query against `cfg` and builds a matching response.
///
/// Returns `Some((response_bytes, unicast_requested))` when at least one question
/// matches `<hostname>.local`, `_http._tcp.local`, `_services._dns-sd._udp.local`,
/// or `<instance>._http._tcp.local`. Returns `None` when nothing matches.
///
/// # Examples
///
/// ```
/// use gprint::mdns::{build_response_for_query, MdnsServiceConfig, DEFAULT_TTL_SECS};
///
/// let cfg = MdnsServiceConfig {
///     hostname: "gprint",
///     instance_name: "GPrint",
///     ipv4: [10, 0, 0, 42],
///     http_port: 80,
///     ttl_secs: DEFAULT_TTL_SECS,
/// };
/// let query = [
///     0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
///     6, b'G', b'P', b'R', b'I', b'N', b'T',
///     5, b'l', b'o', b'c', b'a', b'l', 0x00,
///     0x00, 0x01, 0x00, 0x01,
/// ];
/// let (resp, unicast) = build_response_for_query(&query, &cfg).expect("matches gprint.local");
/// assert!(!unicast);
/// assert_eq!(u16::from_be_bytes([resp[6], resp[7]]), 1);
/// assert!(resp.ends_with(&[10, 0, 0, 42]));
/// ```
pub fn build_response_for_query(
    packet: &[u8],
    cfg: &MdnsServiceConfig<'_>,
) -> Option<(Vec<u8>, bool)> {
    let questions = parse_query_questions(packet);
    if questions.is_empty() {
        return None;
    }

    let host_fqdn = host_fqdn(cfg.hostname);
    let instance = instance_name_or_default(cfg.instance_name);
    let instance_fqdn = format!("{instance}._http._tcp.local");
    let instance_fqdn_lower = instance_fqdn.to_ascii_lowercase();

    let mut ans_a = false;
    let mut ans_http_ptr = false;
    let mut ans_meta_ptr = false;
    let mut ans_srv = false;
    let mut ans_txt = false;

    let mut add_srv = false;
    let mut add_txt = false;
    let mut add_a = false;

    let mut matched_any = false;
    let mut unicast_requested = false;

    for q in &questions {
        let mut q_matched = false;
        if q.qname == host_fqdn {
            if matches!(q.qtype, QTYPE_A | QTYPE_ANY) {
                ans_a = true;
                q_matched = true;
            }
        } else if q.qname == "_http._tcp.local" {
            if matches!(q.qtype, QTYPE_PTR | QTYPE_ANY) {
                ans_http_ptr = true;
                add_srv = true;
                add_txt = true;
                add_a = true;
                q_matched = true;
            }
        } else if q.qname == "_services._dns-sd._udp.local" {
            if matches!(q.qtype, QTYPE_PTR | QTYPE_ANY) {
                ans_meta_ptr = true;
                q_matched = true;
            }
        } else if q.qname == instance_fqdn_lower {
            match q.qtype {
                QTYPE_SRV => {
                    ans_srv = true;
                    add_a = true;
                    q_matched = true;
                }
                QTYPE_TXT => {
                    ans_txt = true;
                    q_matched = true;
                }
                QTYPE_ANY => {
                    ans_srv = true;
                    ans_txt = true;
                    add_a = true;
                    q_matched = true;
                }
                _ => {}
            }
        }

        if q_matched {
            matched_any = true;
            unicast_requested |= q.unicast_response;
        }
    }

    if !matched_any {
        return None;
    }

    // Do not repeat answer records in the Additional section.
    add_srv &= !ans_srv;
    add_txt &= !ans_txt;
    add_a &= !ans_a;

    let ancount =
        ans_a as u16 + ans_http_ptr as u16 + ans_meta_ptr as u16 + ans_srv as u16 + ans_txt as u16;
    let arcount = add_srv as u16 + add_txt as u16 + add_a as u16;

    let mut pkt = Vec::with_capacity(256);
    write_header(&mut pkt, ancount, arcount);

    if ans_meta_ptr {
        append_meta_ptr(&mut pkt, cfg.ttl_secs);
    }
    if ans_http_ptr {
        append_http_ptr(&mut pkt, &instance_fqdn, cfg.ttl_secs);
    }
    if ans_srv {
        append_srv(
            &mut pkt,
            &instance_fqdn,
            &host_fqdn,
            cfg.http_port,
            cfg.ttl_secs,
        );
    }
    if ans_txt {
        append_txt(&mut pkt, &instance_fqdn, cfg.ttl_secs);
    }
    if ans_a {
        append_a(&mut pkt, &host_fqdn, cfg.ipv4, cfg.ttl_secs);
    }

    if add_srv {
        append_srv(
            &mut pkt,
            &instance_fqdn,
            &host_fqdn,
            cfg.http_port,
            cfg.ttl_secs,
        );
    }
    if add_txt {
        append_txt(&mut pkt, &instance_fqdn, cfg.ttl_secs);
    }
    if add_a {
        append_a(&mut pkt, &host_fqdn, cfg.ipv4, cfg.ttl_secs);
    }

    Some((pkt, unicast_requested))
}

fn host_fqdn(raw_hostname: &str) -> String {
    let trimmed = raw_hostname.trim().trim_end_matches('.');
    let without_local =
        if trimmed.len() >= 6 && trimmed[trimmed.len() - 6..].eq_ignore_ascii_case(".local") {
            &trimmed[..trimmed.len() - 6]
        } else {
            trimmed
        };
    let clean = without_local.trim_end_matches('.');
    let label = if clean.is_empty() { "gprint" } else { clean };
    let mut fqdn = String::with_capacity(label.len() + 6);
    for b in label.as_bytes() {
        fqdn.push((*b as char).to_ascii_lowercase());
    }
    fqdn.push_str(".local");
    fqdn
}

fn instance_name_or_default(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "GPrint"
    } else {
        trimmed
    }
}

fn decode_name(packet: &[u8], start: usize) -> Option<(String, usize)> {
    let mut pos = start;
    let mut end_offset = None;
    let mut jumps = 0usize;
    let mut name = String::new();

    loop {
        if pos >= packet.len() {
            return None;
        }
        let len = packet[pos];
        if (len & 0xC0) == 0xC0 {
            if pos + 1 >= packet.len() {
                return None;
            }
            if jumps >= MAX_COMPRESSION_JUMPS {
                return None;
            }
            let ptr = (u16::from_be_bytes([len & 0x3F, packet[pos + 1]])) as usize;
            if ptr >= packet.len() {
                return None;
            }
            if end_offset.is_none() {
                end_offset = Some(pos + 2);
            }
            pos = ptr;
            jumps += 1;
            continue;
        }

        // Other two-bit high tags (0x40 / 0x80) are invalid DNS label types.
        if (len & 0xC0) != 0 {
            return None;
        }

        if len == 0 {
            let final_offset = end_offset.unwrap_or(pos + 1);
            return Some((name, final_offset));
        }

        let label_len = len as usize;
        pos += 1;
        if pos + label_len > packet.len() {
            return None;
        }
        if !name.is_empty() {
            name.push('.');
        }
        let label_str = core::str::from_utf8(&packet[pos..pos + label_len]).ok()?;
        for ch in label_str.chars() {
            name.push(ch.to_ascii_lowercase());
        }
        pos += label_len;
    }
}

fn write_header(out: &mut Vec<u8>, ancount: u16, arcount: u16) {
    // ID = 0 (RFC 6762 Section 18), FLAGS = 0x8400 (QR=1, AA=1).
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0x8400u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // QDCOUNT
    out.extend_from_slice(&ancount.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    out.extend_from_slice(&arcount.to_be_bytes());
}

fn encode_dns_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() {
            continue;
        }
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
}

fn append_rr_header(
    out: &mut Vec<u8>,
    owner: &str,
    rr_type: u16,
    rr_class: u16,
    ttl_secs: u32,
    rdata_len: u16,
) {
    encode_dns_name(out, owner);
    out.extend_from_slice(&rr_type.to_be_bytes());
    out.extend_from_slice(&rr_class.to_be_bytes());
    out.extend_from_slice(&ttl_secs.to_be_bytes());
    out.extend_from_slice(&rdata_len.to_be_bytes());
}

fn append_a(out: &mut Vec<u8>, host_fqdn: &str, ipv4: [u8; 4], ttl_secs: u32) {
    append_rr_header(out, host_fqdn, QTYPE_A, CLASS_IN_CACHE_FLUSH, ttl_secs, 4);
    out.extend_from_slice(&ipv4);
}

fn append_meta_ptr(out: &mut Vec<u8>, ttl_secs: u32) {
    let mut rdata = Vec::with_capacity(32);
    encode_dns_name(&mut rdata, "_http._tcp.local");
    append_rr_header(
        out,
        "_services._dns-sd._udp.local",
        QTYPE_PTR,
        CLASS_IN,
        ttl_secs,
        rdata.len() as u16,
    );
    out.extend_from_slice(&rdata);
}

fn append_http_ptr(out: &mut Vec<u8>, instance_fqdn: &str, ttl_secs: u32) {
    let mut rdata = Vec::with_capacity(48);
    encode_dns_name(&mut rdata, instance_fqdn);
    append_rr_header(
        out,
        "_http._tcp.local",
        QTYPE_PTR,
        CLASS_IN,
        ttl_secs,
        rdata.len() as u16,
    );
    out.extend_from_slice(&rdata);
}

fn append_srv(
    out: &mut Vec<u8>,
    instance_fqdn: &str,
    target_host_fqdn: &str,
    port: u16,
    ttl_secs: u32,
) {
    let mut rdata = Vec::with_capacity(48);
    rdata.extend_from_slice(&0u16.to_be_bytes()); // priority
    rdata.extend_from_slice(&0u16.to_be_bytes()); // weight
    rdata.extend_from_slice(&port.to_be_bytes());
    encode_dns_name(&mut rdata, target_host_fqdn);

    append_rr_header(
        out,
        instance_fqdn,
        QTYPE_SRV,
        CLASS_IN_CACHE_FLUSH,
        ttl_secs,
        rdata.len() as u16,
    );
    out.extend_from_slice(&rdata);
}

fn append_txt(out: &mut Vec<u8>, instance_fqdn: &str, ttl_secs: u32) {
    const TXT_PATH: &[u8] = b"\x06path=/";
    append_rr_header(
        out,
        instance_fqdn,
        QTYPE_TXT,
        CLASS_IN_CACHE_FLUSH,
        ttl_secs,
        TXT_PATH.len() as u16,
    );
    out.extend_from_slice(TXT_PATH);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn test_cfg() -> MdnsServiceConfig<'static> {
        MdnsServiceConfig {
            hostname: "gprint",
            instance_name: "GPrint",
            ipv4: [192, 168, 1, 88],
            http_port: 80,
            ttl_secs: DEFAULT_TTL_SECS,
        }
    }

    fn build_query(questions: &[(&str, u16, bool)]) -> Vec<u8> {
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&0u16.to_be_bytes());
        pkt.extend_from_slice(&0u16.to_be_bytes());
        pkt.extend_from_slice(&(questions.len() as u16).to_be_bytes());
        pkt.extend_from_slice(&[0; 6]);
        for (name, qtype, qu) in questions {
            encode_dns_name(&mut pkt, name);
            pkt.extend_from_slice(&qtype.to_be_bytes());
            let qclass = if *qu { 0x8001u16 } else { 0x0001u16 };
            pkt.extend_from_slice(&qclass.to_be_bytes());
        }
        pkt
    }

    #[test]
    fn responds_case_insensitively_to_host_a_query() {
        let query = build_query(&[("GPRINT.LOCAL", QTYPE_A, true)]);
        let (resp, unicast) = build_response_for_query(&query, &test_cfg()).unwrap();
        assert!(unicast);
        assert_eq!(u16::from_be_bytes([resp[6], resp[7]]), 1);
        assert_eq!(u16::from_be_bytes([resp[10], resp[11]]), 0);
        assert!(resp.ends_with(&[192, 168, 1, 88]));
    }

    #[test]
    fn responds_to_http_ptr_with_additional_srv_txt_and_a() {
        let query = build_query(&[("_http._tcp.local", QTYPE_PTR, false)]);
        let (resp, unicast) = build_response_for_query(&query, &test_cfg()).unwrap();
        assert!(!unicast);
        // 1 answer (PTR), 3 additional (SRV, TXT, A).
        assert_eq!(u16::from_be_bytes([resp[6], resp[7]]), 1);
        assert_eq!(u16::from_be_bytes([resp[10], resp[11]]), 3);
        assert!(resp.ends_with(&[192, 168, 1, 88]));
    }

    #[test]
    fn responds_to_services_dnssd_meta_query() {
        let query = build_query(&[("_services._dns-sd._udp.local", QTYPE_PTR, false)]);
        let (resp, _) = build_response_for_query(&query, &test_cfg()).unwrap();
        assert_eq!(u16::from_be_bytes([resp[6], resp[7]]), 1);
    }

    #[test]
    fn ignores_unrelated_queries_and_responses() {
        let unrelated = build_query(&[("printer.local", QTYPE_A, false)]);
        assert!(build_response_for_query(&unrelated, &test_cfg()).is_none());

        let mut response_pkt = build_query(&[("gprint.local", QTYPE_A, false)]);
        response_pkt[2] = 0x84; // Set QR=1.
        assert!(parse_query_questions(&response_pkt).is_empty());
        assert!(build_response_for_query(&response_pkt, &test_cfg()).is_none());
    }

    #[test]
    fn handles_compressed_names_and_guards_pointer_loops() {
        // Question 1: "sub.gprint.local" at offset 12.
        // Question 2: pointer to "gprint.local" at offset 16 (12 + 1 + 3).
        let mut pkt = vec![0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0, 0, 0, 0, 0, 0];
        encode_dns_name(&mut pkt, "sub.gprint.local");
        pkt.extend_from_slice(&QTYPE_A.to_be_bytes());
        pkt.extend_from_slice(&CLASS_IN.to_be_bytes());
        // Pointer to offset 16 (the "gprint" label) + QTYPE_A + CLASS_IN.
        pkt.extend_from_slice(&[0xC0, 16, 0x00, 0x01, 0x00, 0x01]);

        let qs = parse_query_questions(&pkt);
        assert_eq!(qs.len(), 2);
        assert_eq!(qs[0].qname, "sub.gprint.local");
        assert_eq!(qs[1].qname, "gprint.local");

        // Self-pointing compression loop must return empty rather than spinning.
        let loop_pkt = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 12, 0x00, 0x01, 0x00, 0x01,
        ];
        assert!(parse_query_questions(&loop_pkt).is_empty());
    }

    #[test]
    fn normalizes_hostname_with_trailing_local_or_dot() {
        let cfg = MdnsServiceConfig {
            hostname: "my-printer.local.",
            instance_name: "GPrint",
            ipv4: [172, 16, 0, 5],
            http_port: 80,
            ttl_secs: DEFAULT_TTL_SECS,
        };
        let query = build_query(&[("my-printer.local", QTYPE_A, false)]);
        let (resp, _) = build_response_for_query(&query, &cfg).unwrap();
        assert!(resp.ends_with(&[172, 16, 0, 5]));
    }
}
