//! Pure-Rust `#![no_std]` minimal DHCPv4 server (RFC 2131) for ESP32-C6 SoftAP.
//!
//! Handles `DHCPDISCOVER`, `DHCPREQUEST`, `DHCPDECLINE`, and `DHCPRELEASE` for a
//! `/24` IPv4 pool so 3D printers joining the ESP32-C6 access point receive a
//! deterministic IPv4 lease, subnet mask, default gateway, and DNS server.

use alloc::vec;
use alloc::vec::Vec;

/// Standard DHCPv4 server UDP port (RFC 2131).
pub const DHCP_SERVER_PORT: u16 = 67;

/// Standard DHCPv4 client UDP port (RFC 2131).
pub const DHCP_CLIENT_PORT: u16 = 68;

/// Default SoftAP gateway IPv4 address (`192.168.4.1`).
pub const DEFAULT_AP_IP: [u8; 4] = [192, 168, 4, 1];

/// Default `/24` subnet mask (`255.255.255.0`).
pub const DEFAULT_SUBNET_MASK: [u8; 4] = [255, 255, 255, 0];

/// Default first host octet allocated in the SoftAP DHCP pool (`192.168.4.10`).
pub const DEFAULT_POOL_START: u8 = 10;

/// Number of IPv4 addresses managed by [`DhcpServer`].
pub const DEFAULT_POOL_SIZE: usize = 16;

/// Default DHCP lease duration in seconds (1 hour).
pub const DEFAULT_LEASE_SECS: u32 = 3600;

const BOOTP_MIN_LEN: usize = 240;
const DHCP_REPLY_MIN_LEN: usize = 300;
const MAGIC_COOKIE: [u8; 4] = [99, 130, 83, 99];

const OP_BOOTREQUEST: u8 = 1;
const OP_BOOTREPLY: u8 = 2;
const HTYPE_ETHERNET: u8 = 1;
const HLEN_MAC: u8 = 6;

const DHCP_DISCOVER: u8 = 1;
const DHCP_OFFER: u8 = 2;
const DHCP_REQUEST: u8 = 3;
const DHCP_DECLINE: u8 = 4;
const DHCP_ACK: u8 = 5;
const DHCP_NAK: u8 = 6;
const DHCP_RELEASE: u8 = 7;

const OPT_PAD: u8 = 0;
const OPT_SUBNET_MASK: u8 = 1;
const OPT_ROUTER: u8 = 3;
const OPT_DNS_SERVER: u8 = 6;
const OPT_REQUESTED_IP: u8 = 50;
const OPT_LEASE_TIME: u8 = 51;
const OPT_MESSAGE_TYPE: u8 = 53;
const OPT_SERVER_ID: u8 = 54;
const OPT_END: u8 = 255;

/// Serialized DHCPv4 server response ready to send to `255.255.255.255:68`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpReply {
    /// Complete wire-format BOOTP/DHCP packet bytes (padded to at least 300 bytes).
    pub payload: Vec<u8>,
    /// Assigned client IPv4 address (or `[0, 0, 0, 0]` for `DHCPNAK`).
    pub assigned_ip: [u8; 4],
    /// Client Ethernet MAC address copied from `chaddr`.
    pub client_mac: [u8; 6],
    /// `true` when this packet confirms an active lease (`DHCPACK`).
    pub is_ack: bool,
}

/// Stateful `#![no_std]` DHCPv4 server backed by a fixed MAC-to-IP lease table.
///
/// # Examples
///
/// ```
/// use gprint::dhcp::{
///     DhcpServer, DEFAULT_AP_IP, DEFAULT_LEASE_SECS, DEFAULT_POOL_START, DEFAULT_SUBNET_MASK,
/// };
///
/// let mut server = DhcpServer::new(
///     DEFAULT_AP_IP,
///     DEFAULT_SUBNET_MASK,
///     DEFAULT_POOL_START,
///     DEFAULT_LEASE_SECS,
/// );
/// let mac = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
///
/// // Build a minimal DHCPDISCOVER packet.
/// let mut discover = vec![0u8; 300];
/// discover[0] = 1; // BOOTREQUEST
/// discover[1] = 1; // Ethernet
/// discover[2] = 6; // HLEN
/// discover[4..8].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
/// discover[28..34].copy_from_slice(&mac);
/// discover[236..240].copy_from_slice(&[99, 130, 83, 99]);
/// discover[240..244].copy_from_slice(&[53, 1, 1, 255]); // DHCPDISCOVER
///
/// let offer = server.handle_packet(&discover).expect("DHCPOFFER reply");
/// assert!(!offer.is_ack);
/// assert_eq!(&offer.assigned_ip[..3], &[192, 168, 4]);
/// ```
#[derive(Debug, Clone)]
pub struct DhcpServer {
    server_ip: [u8; 4],
    subnet_mask: [u8; 4],
    pool_start: u8,
    lease_secs: u32,
    leases: [Option<[u8; 6]>; DEFAULT_POOL_SIZE],
    next_evict: usize,
}

struct ParsedOptions {
    msg_type: Option<u8>,
    requested_ip: Option<[u8; 4]>,
    server_id: Option<[u8; 4]>,
}

impl DhcpServer {
    /// Creates a DHCPv4 server managing [`DEFAULT_POOL_SIZE`] sequential host addresses
    /// starting at `pool_start` inside `server_ip`'s `/24` prefix.
    pub const fn new(
        server_ip: [u8; 4],
        subnet_mask: [u8; 4],
        pool_start: u8,
        lease_secs: u32,
    ) -> Self {
        Self {
            server_ip,
            subnet_mask,
            pool_start,
            lease_secs,
            leases: [None; DEFAULT_POOL_SIZE],
            next_evict: 0,
        }
    }

    /// Returns the IPv4 address currently leased to `mac`, if any.
    pub fn assigned_ip_for_mac(&self, mac: [u8; 6]) -> Option<[u8; 4]> {
        let idx = self.find_mac_slot(mac)?;
        Some(self.ip_for_slot(idx))
    }

    /// Processes a raw UDP payload received on port 67 and returns a reply packet if needed.
    pub fn handle_packet(&mut self, packet: &[u8]) -> Option<DhcpReply> {
        if packet.len() < BOOTP_MIN_LEN {
            return None;
        }
        if packet[0] != OP_BOOTREQUEST || packet[1] != HTYPE_ETHERNET || packet[2] != HLEN_MAC {
            return None;
        }
        if packet[236..240] != MAGIC_COOKIE {
            return None;
        }

        let mut client_mac = [0u8; 6];
        client_mac.copy_from_slice(&packet[28..34]);
        let ciaddr = [packet[12], packet[13], packet[14], packet[15]];
        let opts = parse_options(&packet[240..]);
        let msg_type = opts.msg_type?;

        match msg_type {
            DHCP_DISCOVER => {
                let assigned_ip = self.allocate_for_mac(client_mac, opts.requested_ip);
                let payload = self.build_reply_packet(packet, DHCP_OFFER, assigned_ip);
                Some(DhcpReply {
                    payload,
                    assigned_ip,
                    client_mac,
                    is_ack: false,
                })
            }
            DHCP_REQUEST => {
                if let Some(sid) = opts.server_id {
                    if sid != self.server_ip {
                        return None;
                    }
                }

                let desired_ip = opts
                    .requested_ip
                    .or_else(|| (ciaddr != [0, 0, 0, 0]).then_some(ciaddr));

                if let Some(ip) = desired_ip {
                    if let Some(slot) = self.slot_for_ip(ip) {
                        if let Some(owner) = self.leases[slot] {
                            if owner != client_mac {
                                let payload = self.build_reply_packet(packet, DHCP_NAK, [0; 4]);
                                return Some(DhcpReply {
                                    payload,
                                    assigned_ip: [0; 4],
                                    client_mac,
                                    is_ack: false,
                                });
                            }
                        }
                        self.clear_mac(client_mac);
                        self.leases[slot] = Some(client_mac);
                        let payload = self.build_reply_packet(packet, DHCP_ACK, ip);
                        Some(DhcpReply {
                            payload,
                            assigned_ip: ip,
                            client_mac,
                            is_ack: true,
                        })
                    } else {
                        let payload = self.build_reply_packet(packet, DHCP_NAK, [0; 4]);
                        Some(DhcpReply {
                            payload,
                            assigned_ip: [0; 4],
                            client_mac,
                            is_ack: false,
                        })
                    }
                } else {
                    let assigned_ip = self.allocate_for_mac(client_mac, None);
                    let payload = self.build_reply_packet(packet, DHCP_ACK, assigned_ip);
                    Some(DhcpReply {
                        payload,
                        assigned_ip,
                        client_mac,
                        is_ack: true,
                    })
                }
            }
            DHCP_RELEASE | DHCP_DECLINE => {
                self.clear_mac(client_mac);
                None
            }
            _ => None,
        }
    }

    fn find_mac_slot(&self, mac: [u8; 6]) -> Option<usize> {
        self.leases.iter().position(|entry| *entry == Some(mac))
    }

    fn clear_mac(&mut self, mac: [u8; 6]) {
        for slot in &mut self.leases {
            if *slot == Some(mac) {
                *slot = None;
            }
        }
    }

    fn ip_for_slot(&self, slot: usize) -> [u8; 4] {
        [
            self.server_ip[0],
            self.server_ip[1],
            self.server_ip[2],
            self.pool_start.saturating_add(slot as u8),
        ]
    }

    fn slot_for_ip(&self, ip: [u8; 4]) -> Option<usize> {
        if ip[0..3] != self.server_ip[0..3] {
            return None;
        }
        let end = self.pool_start.saturating_add(DEFAULT_POOL_SIZE as u8 - 1);
        if ip[3] < self.pool_start || ip[3] > end {
            return None;
        }
        let slot = (ip[3] - self.pool_start) as usize;
        let resolved = self.ip_for_slot(slot);
        (resolved == ip && resolved != self.server_ip).then_some(slot)
    }

    fn allocate_for_mac(&mut self, mac: [u8; 6], requested_ip: Option<[u8; 4]>) -> [u8; 4] {
        if let Some(ip) = requested_ip {
            if let Some(slot) = self.slot_for_ip(ip) {
                if self.leases[slot].is_none() || self.leases[slot] == Some(mac) {
                    self.clear_mac(mac);
                    self.leases[slot] = Some(mac);
                    return self.ip_for_slot(slot);
                }
            }
        }

        if let Some(slot) = self.find_mac_slot(mac) {
            return self.ip_for_slot(slot);
        }

        let start = mac_hash(mac) % DEFAULT_POOL_SIZE;
        for offset in 0..DEFAULT_POOL_SIZE {
            let slot = (start + offset) % DEFAULT_POOL_SIZE;
            if self.leases[slot].is_none() {
                self.leases[slot] = Some(mac);
                return self.ip_for_slot(slot);
            }
        }

        let evict_slot = self.next_evict % DEFAULT_POOL_SIZE;
        self.next_evict = (evict_slot + 1) % DEFAULT_POOL_SIZE;
        self.leases[evict_slot] = Some(mac);
        self.ip_for_slot(evict_slot)
    }

    fn build_reply_packet(&self, req: &[u8], dhcp_type: u8, yiaddr: [u8; 4]) -> Vec<u8> {
        let mut out = vec![0u8; DHCP_REPLY_MIN_LEN];
        out[0] = OP_BOOTREPLY;
        out[1] = HTYPE_ETHERNET;
        out[2] = HLEN_MAC;
        out[3] = 0; // hops
        out[4..8].copy_from_slice(&req[4..8]); // xid
        out[8..10].copy_from_slice(&0u16.to_be_bytes()); // secs
        out[10..12].copy_from_slice(&req[10..12]); // flags
        out[12..16].copy_from_slice(&[0; 4]); // ciaddr
        out[16..20].copy_from_slice(&yiaddr); // yiaddr
        out[20..24].copy_from_slice(&self.server_ip); // siaddr
        out[24..28].copy_from_slice(&req[24..28]); // giaddr
        out[28..44].copy_from_slice(&req[28..44]); // chaddr
        out[236..240].copy_from_slice(&MAGIC_COOKIE);

        let mut pos = 240usize;
        // Option 53: DHCP Message Type
        pos = write_opt(&mut out, pos, OPT_MESSAGE_TYPE, &[dhcp_type]);
        // Option 54: Server Identifier
        pos = write_opt(&mut out, pos, OPT_SERVER_ID, &self.server_ip);

        if dhcp_type != DHCP_NAK {
            let lease_be = self.lease_secs.to_be_bytes();
            pos = write_opt(&mut out, pos, OPT_LEASE_TIME, &lease_be);
            pos = write_opt(&mut out, pos, OPT_SUBNET_MASK, &self.subnet_mask);
            pos = write_opt(&mut out, pos, OPT_ROUTER, &self.server_ip);
            pos = write_opt(&mut out, pos, OPT_DNS_SERVER, &self.server_ip);
        }

        if pos < out.len() {
            out[pos] = OPT_END;
        } else {
            out.push(OPT_END);
        }
        out
    }
}

fn write_opt(buf: &mut Vec<u8>, pos: usize, code: u8, data: &[u8]) -> usize {
    let needed = pos + 2 + data.len();
    if needed > buf.len() {
        buf.resize(needed + 1, 0);
    }
    buf[pos] = code;
    buf[pos + 1] = data.len() as u8;
    buf[pos + 2..pos + 2 + data.len()].copy_from_slice(data);
    pos + 2 + data.len()
}

fn mac_hash(mac: [u8; 6]) -> usize {
    let mut acc = 0u32;
    for b in mac {
        acc = acc.wrapping_mul(33).wrapping_add(b as u32);
    }
    acc as usize
}

fn parse_options(bytes: &[u8]) -> ParsedOptions {
    let mut parsed = ParsedOptions {
        msg_type: None,
        requested_ip: None,
        server_id: None,
    };

    let mut i = 0usize;
    while i < bytes.len() {
        let code = bytes[i];
        match code {
            OPT_PAD => {
                i += 1;
            }
            OPT_END => break,
            _ => {
                if i + 1 >= bytes.len() {
                    break;
                }
                let len = bytes[i + 1] as usize;
                let data_start = i + 2;
                let Some(data_end) = data_start.checked_add(len) else {
                    break;
                };
                if data_end > bytes.len() {
                    break;
                }
                let data = &bytes[data_start..data_end];
                match code {
                    OPT_MESSAGE_TYPE if len == 1 => parsed.msg_type = Some(data[0]),
                    OPT_REQUESTED_IP if len == 4 => {
                        parsed.requested_ip = Some([data[0], data[1], data[2], data[3]]);
                    }
                    OPT_SERVER_ID if len == 4 => {
                        parsed.server_id = Some([data[0], data[1], data[2], data[3]]);
                    }
                    _ => {}
                }
                i = data_end;
            }
        }
    }

    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_server() -> DhcpServer {
        DhcpServer::new(
            DEFAULT_AP_IP,
            DEFAULT_SUBNET_MASK,
            DEFAULT_POOL_START,
            DEFAULT_LEASE_SECS,
        )
    }

    fn build_request_packet(
        mac: [u8; 6],
        msg_type: u8,
        requested_ip: Option<[u8; 4]>,
        server_id: Option<[u8; 4]>,
        ciaddr: [u8; 4],
    ) -> Vec<u8> {
        let mut pkt = vec![0u8; 300];
        pkt[0] = OP_BOOTREQUEST;
        pkt[1] = HTYPE_ETHERNET;
        pkt[2] = HLEN_MAC;
        pkt[4..8].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        pkt[12..16].copy_from_slice(&ciaddr);
        pkt[28..34].copy_from_slice(&mac);
        pkt[236..240].copy_from_slice(&MAGIC_COOKIE);

        let mut pos = 240usize;
        pos = write_opt(&mut pkt, pos, OPT_MESSAGE_TYPE, &[msg_type]);
        if let Some(ip) = requested_ip {
            pos = write_opt(&mut pkt, pos, OPT_REQUESTED_IP, &ip);
        }
        if let Some(sid) = server_id {
            pos = write_opt(&mut pkt, pos, OPT_SERVER_ID, &sid);
        }
        pkt[pos] = OPT_END;
        pkt
    }

    fn find_opt(pkt: &[u8], target_code: u8) -> Option<Vec<u8>> {
        let mut i = 240usize;
        while i < pkt.len() {
            match pkt[i] {
                OPT_PAD => i += 1,
                OPT_END => break,
                code => {
                    let len = *pkt.get(i + 1)? as usize;
                    let data = pkt.get(i + 2..i + 2 + len)?;
                    if code == target_code {
                        return Some(data.to_vec());
                    }
                    i += 2 + len;
                }
            }
        }
        None
    }

    #[test]
    fn discover_offer_request_ack_handshake() {
        let mut server = test_server();
        let mac = [0xAA, 0xBB, 0xCC, 0x01, 0x02, 0x03];

        let discover = build_request_packet(mac, DHCP_DISCOVER, None, None, [0; 4]);
        let offer = server.handle_packet(&discover).unwrap();
        assert!(!offer.is_ack);
        assert!(offer.payload.len() >= 300);
        assert_eq!(
            find_opt(&offer.payload, OPT_MESSAGE_TYPE),
            Some(vec![DHCP_OFFER])
        );
        assert_eq!(
            find_opt(&offer.payload, OPT_SERVER_ID),
            Some(DEFAULT_AP_IP.to_vec())
        );

        let req = build_request_packet(
            mac,
            DHCP_REQUEST,
            Some(offer.assigned_ip),
            Some(DEFAULT_AP_IP),
            [0; 4],
        );
        let ack = server.handle_packet(&req).unwrap();
        assert!(ack.is_ack);
        assert_eq!(ack.assigned_ip, offer.assigned_ip);
        assert_eq!(&ack.payload[16..20], &offer.assigned_ip);
        assert_eq!(
            find_opt(&ack.payload, OPT_MESSAGE_TYPE),
            Some(vec![DHCP_ACK])
        );
        assert_eq!(
            find_opt(&ack.payload, OPT_SUBNET_MASK),
            Some(DEFAULT_SUBNET_MASK.to_vec())
        );
        assert_eq!(
            find_opt(&ack.payload, OPT_ROUTER),
            Some(DEFAULT_AP_IP.to_vec())
        );
        assert_eq!(
            find_opt(&ack.payload, OPT_DNS_SERVER),
            Some(DEFAULT_AP_IP.to_vec())
        );
        assert_eq!(
            find_opt(&ack.payload, OPT_LEASE_TIME),
            Some(DEFAULT_LEASE_SECS.to_be_bytes().to_vec())
        );
        assert_eq!(server.assigned_ip_for_mac(mac), Some(ack.assigned_ip));
    }

    #[test]
    fn deterministic_ip_per_mac_and_distinct_for_two_printers() {
        let mut server = test_server();
        let mac1 = [0x02, 0x00, 0x00, 0x00, 0x00, 0x11];
        let mac2 = [0x02, 0x00, 0x00, 0x00, 0x00, 0x22];

        let d1 = server
            .handle_packet(&build_request_packet(
                mac1,
                DHCP_DISCOVER,
                None,
                None,
                [0; 4],
            ))
            .unwrap();
        let d2 = server
            .handle_packet(&build_request_packet(
                mac2,
                DHCP_DISCOVER,
                None,
                None,
                [0; 4],
            ))
            .unwrap();
        let d1_again = server
            .handle_packet(&build_request_packet(
                mac1,
                DHCP_DISCOVER,
                None,
                None,
                [0; 4],
            ))
            .unwrap();

        assert_ne!(d1.assigned_ip, d2.assigned_ip);
        assert_eq!(d1.assigned_ip, d1_again.assigned_ip);
    }

    #[test]
    fn rejects_wrong_server_id_and_naks_out_of_subnet_requests() {
        let mut server = test_server();
        let mac = [0x02, 0xAA, 0xBB, 0xCC, 0xDD, 0x01];

        // Different server identifier -> silently ignore.
        let other_srv = build_request_packet(
            mac,
            DHCP_REQUEST,
            Some([192, 168, 4, 15]),
            Some([192, 168, 1, 1]),
            [0; 4],
        );
        assert!(server.handle_packet(&other_srv).is_none());

        // Wrong subnet -> DHCPNAK.
        let wrong_net = build_request_packet(
            mac,
            DHCP_REQUEST,
            Some([192, 168, 1, 50]),
            Some(DEFAULT_AP_IP),
            [0; 4],
        );
        let nak = server.handle_packet(&wrong_net).unwrap();
        assert!(!nak.is_ack);
        assert_eq!(nak.assigned_ip, [0, 0, 0, 0]);
        assert_eq!(
            find_opt(&nak.payload, OPT_MESSAGE_TYPE),
            Some(vec![DHCP_NAK])
        );
    }

    #[test]
    fn release_frees_lease_and_malformed_options_do_not_panic() {
        let mut server = test_server();
        let mac1 = [0x02, 0x10, 0x20, 0x30, 0x40, 0x50];
        let mac2 = [0x02, 0x10, 0x20, 0x30, 0x40, 0x51];

        let ack = server
            .handle_packet(&build_request_packet(
                mac1,
                DHCP_REQUEST,
                Some([192, 168, 4, 12]),
                Some(DEFAULT_AP_IP),
                [0; 4],
            ))
            .unwrap();
        assert_eq!(ack.assigned_ip, [192, 168, 4, 12]);

        // Second client requesting the leased IP gets NAK.
        let conflict = server
            .handle_packet(&build_request_packet(
                mac2,
                DHCP_REQUEST,
                Some([192, 168, 4, 12]),
                Some(DEFAULT_AP_IP),
                [0; 4],
            ))
            .unwrap();
        assert_eq!(
            find_opt(&conflict.payload, OPT_MESSAGE_TYPE),
            Some(vec![DHCP_NAK])
        );

        // mac1 releases -> mac2 can now acquire 192.168.4.12.
        assert!(server
            .handle_packet(&build_request_packet(
                mac1,
                DHCP_RELEASE,
                None,
                None,
                [0; 4]
            ))
            .is_none());
        assert_eq!(server.assigned_ip_for_mac(mac1), None);

        let ack2 = server
            .handle_packet(&build_request_packet(
                mac2,
                DHCP_REQUEST,
                Some([192, 168, 4, 12]),
                Some(DEFAULT_AP_IP),
                [0; 4],
            ))
            .unwrap();
        assert!(ack2.is_ack);
        assert_eq!(ack2.assigned_ip, [192, 168, 4, 12]);

        // Truncated option length must be ignored cleanly.
        let mut malformed = build_request_packet(mac2, DHCP_DISCOVER, None, None, [0; 4]);
        malformed.truncate(242);
        malformed[240] = OPT_REQUESTED_IP;
        malformed[241] = 200;
        assert!(server.handle_packet(&malformed).is_none());
    }
}
