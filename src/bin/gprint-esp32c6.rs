//! Standalone `#![no_std]` ESP32-C6 firmware for `gprint`.
//!
//! Runs in AP+STA mode (or AP-only when `WIFI_SSID` is empty): connects STA to
//! your main Wi-Fi network for browsers, announces `gprint.local` and
//! `_http._tcp.local` over mDNS, hosts a WPA2-PSK SoftAP with a DHCPv4 server
//! on `192.168.4.1/24` for 3D printers, serves the flash-embedded web app on
//! port 80 of both interfaces, and bridges WebSocket control and TCP printer
//! channels. Build-time environment variables configure it. See the README.

#![no_std]
#![no_main]

extern crate alloc;

use core::cell::RefCell;
use core::future::pending;
use core::mem::ManuallyDrop;
use core::net::Ipv4Addr;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration as CoreDuration;
use embassy_executor::Spawner;
use embassy_futures::select::{select, select4, Either, Either4};
use embassy_net::tcp::TcpSocket;
use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{
    DhcpConfig, IpAddress, IpEndpoint, Ipv4Address, Ipv4Cidr, Runner, Stack, StackResources,
    StaticConfigV4,
};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::pubsub::{PubSubBehavior, PubSubChannel, WaitResult};
use embassy_time::{with_timeout, Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::interrupt::software::SoftwareInterruptControl;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{
    AccessPointConfig, AuthMethod, ClientConfig, ModeConfig, ScanConfig, ScanMethod,
    ScanTypeConfig, WifiController, WifiDevice, WifiEvent,
};
use gprint::dhcp::{
    DhcpServer, DEFAULT_AP_IP, DEFAULT_LEASE_SECS, DEFAULT_POOL_START, DEFAULT_SUBNET_MASK,
    DHCP_CLIENT_PORT, DHCP_SERVER_PORT,
};
use gprint::esp32c6::{init_heap, MAX_AP_WS_CLIENTS, MAX_WS_CLIENTS};
use gprint::http::{
    build_http_headers, build_http_response, build_ws_handshake_response, HttpRequest,
};
use gprint::mdns::{
    build_announcement, build_response_for_query, MdnsServiceConfig, DEFAULT_TTL_SECS,
    MDNS_MULTICAST_IPV4, MDNS_PORT,
};
use gprint::state::{
    decode_channel_frame, encode_channel_frame, ChannelPurpose, ClientMessage, NewPrinterConfig,
    PrinterPhase, ProxyStateHub, ServerMessage,
};
use gprint::ws::{decode_frame_limited, encode_frame, WsOpcode, MAX_CLIENT_PAYLOAD};
use static_cell::StaticCell;

const WIFI_SSID: &str = match option_env!("WIFI_SSID") {
    Some(val) => val,
    None => "",
};
const WIFI_PASS: &str = match option_env!("WIFI_PASS") {
    Some(val) => val,
    None => "",
};
const MDNS_HOST: &str = match option_env!("MDNS_HOST") {
    Some(val) if !val.is_empty() => val,
    _ => "gprint",
};
const AP_SSID: &str = match option_env!("AP_SSID") {
    Some(val) if !val.is_empty() => val,
    _ => "UpStart 3D Printers",
};
// The SoftAP bridges printers to the browser network. A default password
// published in this repository would let anyone nearby join and reach the LAN
// through the bridge, so the build requires one. `AP_PASS=''` builds an open
// access point on purpose.
const AP_PASS: &str = match option_env!("AP_PASS") {
    Some(val) => val,
    None => panic!("set AP_PASS to the SoftAP's WPA2 password (8-63 characters)"),
};
const AP_CHANNEL_RAW: Option<&str> = option_env!("AP_CHANNEL");
const XIAO_ANTENNA: Option<XiaoAntenna> = match option_env!("XIAO_ANTENNA") {
    None => None,
    Some(val) if str_eq(val, "") => None,
    Some(val) if str_eq(val, "external") => Some(XiaoAntenna::External),
    Some(val) if str_eq(val, "internal") => Some(XiaoAntenna::Internal),
    Some(_) => panic!("XIAO_ANTENNA must be 'external' or 'internal'"),
};
const PRINTER_HOST: Option<&str> = option_env!("PRINTER_HOST");
const PRINTER_PORT: Option<&str> = option_env!("PRINTER_PORT");
const PRINTER_NAME: &str = match option_env!("PRINTER_NAME") {
    Some(val) if !val.is_empty() => val,
    _ => "Printer",
};
const PRINTER_DRIVER: &str = match option_env!("PRINTER_DRIVER") {
    Some(val) if !val.is_empty() => val,
    _ => "flashforge",
};

// Reject Wi-Fi settings the radio would refuse at runtime, where the only
// sign would be a serial log message on a headless board. 802.11 limits an
// SSID to 32 bytes. WPA2-PSK takes an 8-63 character passphrase, or a
// 64-digit hex key for the station.
const _: () = {
    assert!(AP_SSID.len() <= 32, "AP_SSID must be at most 32 bytes");
    assert!(WIFI_SSID.len() <= 32, "WIFI_SSID must be at most 32 bytes");
    assert!(
        AP_PASS.is_empty() || (AP_PASS.len() >= 8 && AP_PASS.len() <= 63),
        "AP_PASS must be 8-63 characters, or empty for an open access point"
    );
    assert!(
        WIFI_PASS.is_empty() || (WIFI_PASS.len() >= 8 && WIFI_PASS.len() <= 64),
        "WIFI_PASS must be 8-64 characters, or empty for an open network"
    );
};

const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Antenna choice for the Seeed Studio XIAO ESP32C6's onboard RF switch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum XiaoAntenna {
    Internal,
    External,
}

const HTTP_RX_LEN: usize = 2048;
const HTTP_TX_LEN: usize = 4096;
const CH_RX_LEN: usize = 1024;
const CH_TX_LEN: usize = 2048;
const MAX_HTTP_HEADER_BYTES: usize = 4096;
const STACK_SOCKET_SLOTS: usize = 14;
const AP_STACK_SOCKET_SLOTS: usize = 12;
const TOTAL_WS_WORKERS: usize = MAX_WS_CLIENTS + MAX_AP_WS_CLIENTS;
const AP_SUBNET_PREFIX: [u8; 3] = [DEFAULT_AP_IP[0], DEFAULT_AP_IP[1], DEFAULT_AP_IP[2]];

struct WorkerBuffers {
    http_rx: [u8; HTTP_RX_LEN],
    http_tx: [u8; HTTP_TX_LEN],
}

impl WorkerBuffers {
    const fn new() -> Self {
        Self {
            http_rx: [0; HTTP_RX_LEN],
            http_tx: [0; HTTP_TX_LEN],
        }
    }
}

/// Heap-backed TCP socket whose RX/TX buffers are freed only after `TcpSocket`
/// unregisters itself from the `smoltcp` socket set in `Drop`.
struct OwnedTcpSocket {
    socket: ManuallyDrop<TcpSocket<'static>>,
    rx_ptr: *mut [u8],
    tx_ptr: *mut [u8],
}

impl OwnedTcpSocket {
    fn new(stack: Stack<'static>, rx_len: usize, tx_len: usize) -> Self {
        let rx_ptr = Box::into_raw(vec![0u8; rx_len].into_boxed_slice());
        let tx_ptr = Box::into_raw(vec![0u8; tx_len].into_boxed_slice());
        // SAFETY: `Drop` drops `socket` (removing its handle from `smoltcp`)
        // before reclaiming `rx_ptr` and `tx_ptr`.
        let socket = unsafe { TcpSocket::new(stack, &mut *rx_ptr, &mut *tx_ptr) };
        Self {
            socket: ManuallyDrop::new(socket),
            rx_ptr,
            tx_ptr,
        }
    }
}

impl Drop for OwnedTcpSocket {
    fn drop(&mut self) {
        // SAFETY: `self.socket` is never used after this call, and freeing its
        // backing slices occurs strictly after `TcpSocket::drop` completes.
        unsafe {
            ManuallyDrop::drop(&mut self.socket);
            drop(Box::from_raw(self.rx_ptr));
            drop(Box::from_raw(self.tx_ptr));
        }
    }
}

struct ActiveChannel {
    channel_id: u16,
    printer_id: String,
    purpose: ChannelPurpose,
    conn: OwnedTcpSocket,
    bytes_sent: u64,
    total_bytes: u64,
    last_percent: u8,
}

static HUB: Mutex<CriticalSectionRawMutex, RefCell<ProxyStateHub>> =
    Mutex::new(RefCell::new(ProxyStateHub::new()));
static BROADCAST: PubSubChannel<CriticalSectionRawMutex, Vec<u8>, 8, TOTAL_WS_WORKERS, 1> =
    PubSubChannel::new();

static RADIO_CONTROLLER: StaticCell<esp_radio::Controller<'static>> = StaticCell::new();
static STA_NET_RESOURCES: StaticCell<StackResources<STACK_SOCKET_SLOTS>> = StaticCell::new();
static AP_NET_RESOURCES: StaticCell<StackResources<AP_STACK_SOCKET_SLOTS>> = StaticCell::new();
static WORKER_BUFFERS: StaticCell<[WorkerBuffers; TOTAL_WS_WORKERS]> = StaticCell::new();

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    init_heap();
    select_xiao_antenna(peripherals.GPIO3, peripherals.GPIO14);

    println!(
        "gprint starting on ESP32-C6 (mDNS: {}.local, SoftAP: '{}')",
        MDNS_HOST, AP_SSID
    );
    seed_optional_printer();

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    let sw_int = SoftwareInterruptControl::new(peripherals.SW_INTERRUPT);
    esp_rtos::start(timg0.timer0, sw_int.software_interrupt0);

    let radio = RADIO_CONTROLLER.init(esp_radio::init().expect("esp_radio::init failed"));
    let (controller, interfaces) =
        esp_radio::wifi::new(radio, peripherals.WIFI, esp_radio::wifi::Config::default())
            .expect("esp_radio::wifi::new failed");

    let mut dhcp = DhcpConfig::default();
    dhcp.hostname = heapless::String::try_from(MDNS_HOST).ok();

    let rng = Rng::new();
    let seed = (u64::from(rng.random()) << 32) | u64::from(rng.random());

    let (sta_stack, sta_runner) = embassy_net::new(
        interfaces.sta,
        embassy_net::Config::dhcpv4(dhcp),
        STA_NET_RESOURCES.init(StackResources::<STACK_SOCKET_SLOTS>::new()),
        seed,
    );

    let ap_static = StaticConfigV4 {
        address: Ipv4Cidr::new(Ipv4Address::from_octets(DEFAULT_AP_IP), 24),
        gateway: Some(Ipv4Address::from_octets(DEFAULT_AP_IP)),
        dns_servers: heapless::Vec::new(),
    };
    let (ap_stack, ap_runner) = embassy_net::new(
        interfaces.ap,
        embassy_net::Config::ipv4_static(ap_static),
        AP_NET_RESOURCES.init(StackResources::<AP_STACK_SOCKET_SLOTS>::new()),
        seed.rotate_left(17) ^ 0xA5A5_5A5A,
    );

    spawner
        .spawn(wifi_task(controller))
        .expect("spawn wifi_task");
    spawner
        .spawn(net_task(sta_runner))
        .expect("spawn sta net_task");
    spawner
        .spawn(net_task(ap_runner))
        .expect("spawn ap net_task");
    spawner
        .spawn(mdns_task(sta_stack))
        .expect("spawn mdns_task");
    spawner.spawn(dhcp_task(ap_stack)).expect("spawn dhcp_task");

    let worker_bufs = WORKER_BUFFERS.init([const { WorkerBuffers::new() }; TOTAL_WS_WORKERS]);
    for (idx, bufs) in worker_bufs.iter_mut().enumerate() {
        let listen_stack = if idx < MAX_WS_CLIENTS {
            sta_stack
        } else {
            ap_stack
        };
        spawner
            .spawn(http_worker(idx, listen_stack, sta_stack, ap_stack, bufs))
            .expect("spawn http_worker");
    }
}

/// Routes the radio to the antenna chosen by `XIAO_ANTENNA`.
///
/// The XIAO ESP32C6 has an RF switch between its ceramic antenna and its U.FL
/// connector. Per Seeed's XIAO ESP32C6 guide, driving GPIO3 low powers the
/// switch, and GPIO14 then selects the ceramic antenna when low or the U.FL
/// connector when high. Seeed's example waits 100 ms between the two steps.
/// Without this code the switch stays on the ceramic antenna, so a connected
/// external antenna is ignored.
///
/// Builds without `XIAO_ANTENNA` leave both pins alone. The ESP32-C6-WROOM-1U
/// on the USB-host board has no RF switch and does not use GPIO3 or GPIO14.
fn select_xiao_antenna(
    rf_switch_power: esp_hal::peripherals::GPIO3<'static>,
    antenna_select: esp_hal::peripherals::GPIO14<'static>,
) {
    let Some(antenna) = XIAO_ANTENNA else {
        return;
    };
    let power = Output::new(rf_switch_power, Level::Low, OutputConfig::default());
    Delay::new().delay_millis(100);
    let level = match antenna {
        XiaoAntenna::External => Level::High,
        XiaoAntenna::Internal => Level::Low,
    };
    let select = Output::new(antenna_select, level, OutputConfig::default());
    // The pins must hold their levels for as long as the radio runs.
    core::mem::forget(power);
    core::mem::forget(select);
    println!(
        "XIAO antenna: {}",
        match antenna {
            XiaoAntenna::External => "external U.FL",
            XiaoAntenna::Internal => "internal ceramic",
        }
    );
}

fn seed_optional_printer() {
    let Some(raw_host) = PRINTER_HOST else {
        return;
    };
    let host = raw_host.trim();
    if host.is_empty() {
        return;
    }
    let port = PRINTER_PORT
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(8899);
    HUB.lock(|cell| {
        cell.borrow_mut().register_printer(NewPrinterConfig {
            id: "printer-1".to_string(),
            name: PRINTER_NAME.to_string(),
            model: PRINTER_NAME.to_string(),
            driver_id: PRINTER_DRIVER.to_string(),
            host: host.to_string(),
            port,
        });
    });
    println!(
        "Pre-registered printer '{}' at {}:{}",
        PRINTER_NAME, host, port
    );
}

/// Returns the SoftAP channel from `AP_CHANNEL`, defaulting to 1.
///
/// The ESP32-C6 has one radio, so in AP+STA mode the SoftAP moves to whatever
/// channel the upstream network uses once the station associates. Printers on
/// the SoftAP briefly lose their link while it switches. `AP_CHANNEL` only
/// decides the channel in SoftAP-only builds and before the station connects.
/// Setting it to the upstream network's channel avoids the switch.
fn parse_ap_channel() -> u8 {
    match AP_CHANNEL_RAW.and_then(|s| s.trim().parse::<u8>().ok()) {
        Some(ch) if (1..=13).contains(&ch) => ch,
        _ => 1,
    }
}

#[embassy_executor::task]
async fn wifi_task(mut controller: WifiController<'static>) {
    let ap_auth = if AP_PASS.is_empty() {
        AuthMethod::None
    } else {
        // Explicit WPA2-PSK (CCMP/AES) rather than WPA3-only for printer compatibility.
        AuthMethod::Wpa2Personal
    };
    let ap_config = AccessPointConfig::default()
        .with_ssid(AP_SSID.to_string())
        .with_password(AP_PASS.to_string())
        .with_auth_method(ap_auth)
        .with_channel(parse_ap_channel())
        .with_max_connections(8);

    if WIFI_SSID.is_empty() {
        loop {
            if !matches!(controller.is_started(), Ok(true)) {
                if let Err(err) = controller.set_config(&ModeConfig::AccessPoint(ap_config.clone()))
                {
                    println!("SoftAP config failed: {:?}", err);
                    Timer::after_secs(3).await;
                    continue;
                }
                if let Err(err) = controller.start_async().await {
                    println!("SoftAP start failed: {:?}", err);
                    Timer::after_secs(3).await;
                    continue;
                }
            }
            println!(
                "WIFI_SSID empty; running SoftAP-only mode '{}' at http://{}.{}.{}.{}/",
                AP_SSID, DEFAULT_AP_IP[0], DEFAULT_AP_IP[1], DEFAULT_AP_IP[2], DEFAULT_AP_IP[3]
            );
            pending::<()>().await;
        }
    }

    let sta_auth = if WIFI_PASS.is_empty() {
        AuthMethod::None
    } else {
        // Use WPA as the minimum auth threshold so WPA, WPA2, and WPA2/WPA3 mixed APs are all accepted.
        AuthMethod::Wpa
    };

    let make_sta_config = |channel: Option<u8>| {
        let mut cfg = ClientConfig::default()
            .with_ssid(WIFI_SSID.to_string())
            .with_password(WIFI_PASS.to_string())
            .with_auth_method(sta_auth)
            .with_scan_method(ScanMethod::AllChannels)
            .with_beacon_timeout(30)
            .with_failure_retry_cnt(5);
        if let Some(ch) = channel {
            cfg = cfg.with_channel(ch);
        }
        cfg
    };

    loop {
        if !matches!(controller.is_started(), Ok(true)) {
            let sta_config = make_sta_config(None);
            if let Err(err) =
                controller.set_config(&ModeConfig::ApSta(sta_config, ap_config.clone()))
            {
                println!("Wi-Fi AP+STA config failed: {:?}", err);
                Timer::after_secs(3).await;
                continue;
            }
            if let Err(err) = controller.start_async().await {
                println!("Wi-Fi AP+STA start failed: {:?}", err);
                Timer::after_secs(3).await;
                continue;
            }
            println!(
                "SoftAP ready: SSID '{}' (WPA2-PSK, {}.{}.{}.{}/24)",
                AP_SSID, DEFAULT_AP_IP[0], DEFAULT_AP_IP[1], DEFAULT_AP_IP[2], DEFAULT_AP_IP[3]
            );
        }

        println!("Connecting to Wi-Fi SSID '{}' (30s window)...", WIFI_SSID);
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut connected = false;
        let mut last_aps = Vec::new();
        let mut tried_blind_connect = false;

        while Instant::now() < deadline {
            // Dwell 150-350 ms per channel so we catch beacons (102.4 ms interval) even on busy channels.
            let scan_cfg = ScanConfig::default()
                .with_show_hidden(true)
                .with_scan_type(ScanTypeConfig::Active {
                    min: CoreDuration::from_millis(150),
                    max: CoreDuration::from_millis(350),
                })
                .with_max(16);

            let mut matched_channel: Option<u8> = None;
            if let Ok(aps) = controller.scan_with_config_async(scan_cfg).await {
                let mut best_rssi = i8::MIN;
                for ap in &aps {
                    if ap.ssid == WIFI_SSID && ap.signal_strength >= best_rssi {
                        best_rssi = ap.signal_strength;
                        matched_channel = Some(ap.channel);
                    }
                }
                last_aps = aps;
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.as_millis() == 0 {
                break;
            }

            if let Some(ch) = matched_channel {
                let sta_config = make_sta_config(Some(ch));
                let _ = controller.set_config(&ModeConfig::ApSta(sta_config, ap_config.clone()));
            } else if tried_blind_connect || remaining > Duration::from_secs(10) {
                // Keep waiting/scanning for the SSID beacon instead of failing fast.
                Timer::after_secs(1).await;
                continue;
            } else {
                tried_blind_connect = true;
            }

            match with_timeout(remaining, controller.connect_async()).await {
                Ok(Ok(())) => {
                    println!("Wi-Fi STA connected");
                    connected = true;
                    break;
                }
                Ok(Err(err)) => {
                    println!(
                        "Wi-Fi STA connect attempt returned {:?}; continuing 30s wait...",
                        err
                    );
                    Timer::after_secs(1).await;
                }
                Err(_) => break,
            }
        }

        if connected {
            controller.wait_for_event(WifiEvent::StaDisconnected).await;
            println!("Wi-Fi STA disconnected; retrying in 3s");
            Timer::after_secs(3).await;
        } else {
            println!("Wi-Fi STA connect timed out after 30s; visible 2.4 GHz APs:");
            for ap in &last_aps {
                println!(
                    "  AP: '{}' ch={} rssi={} auth={:?}",
                    ap.ssid, ap.channel, ap.signal_strength, ap.auth_method
                );
            }
            Timer::after_secs(3).await;
        }
    }
}

#[embassy_executor::task(pool_size = 2)]
async fn net_task(mut runner: Runner<'static, WifiDevice<'static>>) {
    runner.run().await;
}

#[embassy_executor::task]
async fn dhcp_task(stack: Stack<'static>) {
    stack.wait_config_up().await;

    let mut rx_meta = [PacketMetadata::EMPTY; 4];
    let mut tx_meta = [PacketMetadata::EMPTY; 4];
    let mut rx_buf = [0u8; 1024];
    let mut tx_buf = [0u8; 1024];
    let mut pkt_buf = [0u8; 600];

    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx_buf, &mut tx_meta, &mut tx_buf);
    if let Err(err) = socket.bind(DHCP_SERVER_PORT) {
        println!("DHCP UDP bind failed: {:?}", err);
        return;
    }

    let mut server = DhcpServer::new(
        DEFAULT_AP_IP,
        DEFAULT_SUBNET_MASK,
        DEFAULT_POOL_START,
        DEFAULT_LEASE_SECS,
    );
    let bcast_ep = IpEndpoint::new(IpAddress::Ipv4(Ipv4Address::BROADCAST), DHCP_CLIENT_PORT);

    println!(
        "DHCPv4 server listening on {}.{}.{}.{}:{} (pool .{}-.{})",
        DEFAULT_AP_IP[0],
        DEFAULT_AP_IP[1],
        DEFAULT_AP_IP[2],
        DEFAULT_AP_IP[3],
        DHCP_SERVER_PORT,
        DEFAULT_POOL_START,
        DEFAULT_POOL_START as usize + gprint::dhcp::DEFAULT_POOL_SIZE - 1
    );

    loop {
        match socket.recv_from(&mut pkt_buf).await {
            Ok((len, _meta)) => {
                if let Some(reply) = server.handle_packet(&pkt_buf[..len]) {
                    let _ = socket.send_to(&reply.payload, bcast_ep).await;
                    if reply.is_ack {
                        println!(
                            "DHCP ACK: {}.{}.{}.{} -> {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                            reply.assigned_ip[0],
                            reply.assigned_ip[1],
                            reply.assigned_ip[2],
                            reply.assigned_ip[3],
                            reply.client_mac[0],
                            reply.client_mac[1],
                            reply.client_mac[2],
                            reply.client_mac[3],
                            reply.client_mac[4],
                            reply.client_mac[5]
                        );
                    }
                }
            }
            Err(_) => {
                Timer::after_millis(50).await;
            }
        }
    }
}

#[embassy_executor::task]
async fn mdns_task(stack: Stack<'static>) {
    stack.wait_config_up().await;

    let mut rx_meta = [PacketMetadata::EMPTY; 4];
    let mut tx_meta = [PacketMetadata::EMPTY; 4];
    let mut rx_buf = [0u8; 1024];
    let mut tx_buf = [0u8; 1024];
    let mut pkt_buf = [0u8; 512];

    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx_buf, &mut tx_meta, &mut tx_buf);
    if let Err(err) = socket.bind(MDNS_PORT) {
        println!("mDNS UDP bind failed: {:?}", err);
        return;
    }

    let multicast_ip = Ipv4Address::from_octets(MDNS_MULTICAST_IPV4);
    if let Err(err) = stack.join_multicast_group(multicast_ip) {
        println!("mDNS multicast join failed: {:?}", err);
    }
    let multicast_ep = IpEndpoint::new(IpAddress::Ipv4(multicast_ip), MDNS_PORT);

    let mut current_ip = wait_ipv4(&stack).await;
    announce_startup(&socket, multicast_ep, current_ip).await;

    loop {
        if let Some(cfg_v4) = stack.config_v4() {
            let latest_ip = cfg_v4.address.address().octets();
            if latest_ip != current_ip {
                current_ip = latest_ip;
                announce_startup(&socket, multicast_ep, current_ip).await;
            }
        }

        let cfg = MdnsServiceConfig {
            hostname: MDNS_HOST,
            instance_name: "GPrint",
            ipv4: current_ip,
            http_port: 80,
            ttl_secs: DEFAULT_TTL_SECS,
        };

        match select(socket.recv_from(&mut pkt_buf), Timer::after_secs(60)).await {
            Either::First(Ok((len, meta))) => {
                if let Some((resp, unicast)) = build_response_for_query(&pkt_buf[..len], &cfg) {
                    let dst = if unicast || meta.endpoint.port != MDNS_PORT {
                        meta.endpoint
                    } else {
                        multicast_ep
                    };
                    let _ = socket.send_to(&resp, dst).await;
                }
            }
            Either::First(Err(_)) => {
                Timer::after_millis(100).await;
            }
            Either::Second(()) => {
                let ann = build_announcement(&cfg);
                let _ = socket.send_to(&ann, multicast_ep).await;
            }
        }
    }
}

async fn wait_ipv4(stack: &Stack<'static>) -> [u8; 4] {
    loop {
        if let Some(cfg) = stack.config_v4() {
            return cfg.address.address().octets();
        }
        Timer::after_millis(100).await;
    }
}

async fn announce_startup(socket: &UdpSocket<'_>, multicast_ep: IpEndpoint, ipv4: [u8; 4]) {
    println!(
        "GPrint ready at http://{}.{}.{}.{}/ (http://{}.local/)",
        ipv4[0], ipv4[1], ipv4[2], ipv4[3], MDNS_HOST
    );
    let cfg = MdnsServiceConfig {
        hostname: MDNS_HOST,
        instance_name: "GPrint",
        ipv4,
        http_port: 80,
        ttl_secs: DEFAULT_TTL_SECS,
    };
    let ann = build_announcement(&cfg);
    for idx in 0..3 {
        let _ = socket.send_to(&ann, multicast_ep).await;
        if idx < 2 {
            Timer::after_secs(1).await;
        }
    }
}

#[embassy_executor::task(pool_size = 6)]
async fn http_worker(
    worker_id: usize,
    listen_stack: Stack<'static>,
    sta_stack: Stack<'static>,
    ap_stack: Stack<'static>,
    bufs: &'static mut WorkerBuffers,
) {
    loop {
        let mut socket = TcpSocket::new(listen_stack, &mut bufs.http_rx, &mut bufs.http_tx);
        socket.set_timeout(Some(Duration::from_secs(30)));

        if let Err(err) = socket.accept(80).await {
            println!("HTTP worker {} accept error: {:?}", worker_id, err);
            Timer::after_millis(50).await;
            continue;
        }

        let mut req_buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 512];
        let parsed = loop {
            match HttpRequest::parse(&req_buf) {
                Ok(Some(req)) => break Some(Ok(req)),
                Ok(None) => {
                    if req_buf.len() >= MAX_HTTP_HEADER_BYTES {
                        break Some(Err(()));
                    }
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => break None,
                        Ok(n) => req_buf.extend_from_slice(&tmp[..n]),
                    }
                }
                Err(_) => break Some(Err(())),
            }
        };

        let Some(req_res) = parsed else {
            socket.close();
            let _ = socket.flush().await;
            continue;
        };

        let Ok(req) = req_res else {
            let resp = build_http_response(
                400,
                "Bad Request",
                "text/plain; charset=utf-8",
                b"Bad Request",
            );
            let _ = write_all_tcp(&mut socket, &resp).await;
            socket.close();
            let _ = socket.flush().await;
            continue;
        };

        let clean_path = req.path.split(['?', '#']).next().unwrap_or("/");
        if req.is_websocket_upgrade && clean_path == "/ws" {
            if let Some(sec_key) = req.sec_websocket_key.as_deref() {
                let handshake = build_ws_handshake_response(sec_key);
                if write_all_tcp(&mut socket, &handshake).await.is_ok() {
                    let leftover = req_buf[req.header_end..].to_vec();
                    drop(req_buf);
                    run_ws_session(socket, leftover, sta_stack, ap_stack).await;
                    continue;
                }
            } else {
                let resp = build_http_response(
                    400,
                    "Bad Request",
                    "text/plain; charset=utf-8",
                    b"Missing Sec-WebSocket-Key",
                );
                let _ = write_all_tcp(&mut socket, &resp).await;
            }
        } else if let Some(asset) = gprint::assets::lookup(clean_path) {
            let headers = build_http_headers(
                200,
                "OK",
                asset.content_type,
                asset.bytes.len(),
                asset.gzip.then_some("gzip"),
            );
            if write_all_tcp(&mut socket, &headers).await.is_ok() {
                let _ = write_all_tcp(&mut socket, asset.bytes).await;
            }
        } else {
            let resp =
                build_http_response(404, "Not Found", "text/plain; charset=utf-8", b"Not Found");
            let _ = write_all_tcp(&mut socket, &resp).await;
        }

        socket.close();
        let _ = socket.flush().await;
    }
}

async fn run_ws_session<'a>(
    mut ws_socket: TcpSocket<'a>,
    mut ws_buf: Vec<u8>,
    sta_stack: Stack<'static>,
    ap_stack: Stack<'static>,
) {
    ws_socket.set_timeout(Some(Duration::from_secs(60)));
    ws_socket.set_keep_alive(Some(Duration::from_secs(20)));

    let Ok(mut bcast_sub) = BROADCAST.subscriber() else {
        ws_socket.close();
        let _ = ws_socket.flush().await;
        return;
    };

    let snapshot = HUB.lock(|c| c.borrow().snapshot());
    if send_json(
        &mut ws_socket,
        &ServerMessage::PrintersSnapshot { printers: snapshot },
    )
    .await
    .is_err()
    {
        ws_socket.close();
        let _ = ws_socket.flush().await;
        return;
    }

    let mut ch0: Option<ActiveChannel> = None;
    let mut ch1: Option<ActiveChannel> = None;
    let mut ws_tmp = [0u8; 1024];
    let mut ch0_tmp = [0u8; 1024];
    let mut ch1_tmp = [0u8; 1024];

    'session: loop {
        loop {
            let (frame, consumed) = match decode_frame_limited(&ws_buf, MAX_CLIENT_PAYLOAD) {
                Ok(Some(decoded)) => decoded,
                Ok(None) => break,
                Err(err) => {
                    let close =
                        encode_frame(WsOpcode::Close, &err.close_code().to_be_bytes(), None);
                    let _ = write_all_tcp(&mut ws_socket, &close).await;
                    break 'session;
                }
            };
            ws_buf.drain(..consumed);
            match frame.opcode {
                WsOpcode::Close => {
                    let close_bytes = encode_frame(WsOpcode::Close, &[], None);
                    let _ = write_all_tcp(&mut ws_socket, &close_bytes).await;
                    break 'session;
                }
                WsOpcode::Ping => {
                    let pong_bytes = encode_frame(WsOpcode::Pong, &frame.payload, None);
                    if write_all_tcp(&mut ws_socket, &pong_bytes).await.is_err() {
                        break 'session;
                    }
                }
                WsOpcode::Text => {
                    if let Ok(text) = core::str::from_utf8(&frame.payload) {
                        match serde_json::from_str::<ClientMessage>(text) {
                            Ok(msg) => {
                                handle_client_message(
                                    msg,
                                    &mut ws_socket,
                                    sta_stack,
                                    ap_stack,
                                    &mut ch0,
                                    &mut ch1,
                                )
                                .await;
                            }
                            Err(err) => {
                                let _ = send_json(
                                    &mut ws_socket,
                                    &ServerMessage::Error {
                                        message: format!("invalid control message: {err}"),
                                    },
                                )
                                .await;
                            }
                        }
                    }
                }
                WsOpcode::Binary => {
                    if let Some((channel_id, payload)) = decode_channel_frame(&frame.payload) {
                        handle_binary_write(
                            channel_id,
                            payload,
                            &mut ws_socket,
                            &mut ch0,
                            &mut ch1,
                        )
                        .await;
                    }
                }
                WsOpcode::Continuation | WsOpcode::Pong => {}
            }
        }

        match select4(
            ws_socket.read(&mut ws_tmp),
            bcast_sub.next_message(),
            read_optional_channel(&mut ch0, &mut ch0_tmp),
            read_optional_channel(&mut ch1, &mut ch1_tmp),
        )
        .await
        {
            Either4::First(Ok(0)) | Either4::First(Err(_)) => break 'session,
            Either4::First(Ok(n)) => {
                ws_buf.extend_from_slice(&ws_tmp[..n]);
            }
            Either4::Second(WaitResult::Message(frame)) => {
                if write_all_tcp(&mut ws_socket, &frame).await.is_err() {
                    break 'session;
                }
            }
            Either4::Second(WaitResult::Lagged(_)) => {
                let snapshot = HUB.lock(|c| c.borrow().snapshot());
                if send_json(
                    &mut ws_socket,
                    &ServerMessage::PrintersSnapshot { printers: snapshot },
                )
                .await
                .is_err()
                {
                    break 'session;
                }
            }
            Either4::Third((cid, Ok(n))) if n > 0 => {
                let framed = encode_channel_frame(cid, &ch0_tmp[..n]);
                let ws_bytes = encode_frame(WsOpcode::Binary, &framed, None);
                if write_all_tcp(&mut ws_socket, &ws_bytes).await.is_err() {
                    break 'session;
                }
            }
            Either4::Third((_, res)) => {
                let reason = match res {
                    Ok(_) => "printer disconnected",
                    Err(_) => "printer read error",
                };
                if let Some(ch) = ch0.take() {
                    teardown_channel(ch, &mut ws_socket, reason).await;
                }
            }
            Either4::Fourth((cid, Ok(n))) if n > 0 => {
                let framed = encode_channel_frame(cid, &ch1_tmp[..n]);
                let ws_bytes = encode_frame(WsOpcode::Binary, &framed, None);
                if write_all_tcp(&mut ws_socket, &ws_bytes).await.is_err() {
                    break 'session;
                }
            }
            Either4::Fourth((_, res)) => {
                let reason = match res {
                    Ok(_) => "printer disconnected",
                    Err(_) => "printer read error",
                };
                if let Some(ch) = ch1.take() {
                    teardown_channel(ch, &mut ws_socket, reason).await;
                }
            }
        }
    }

    if let Some(mut ch) = ch0.take() {
        finish_upload_if_needed(ch.purpose, &ch.printer_id);
        ch.conn.socket.abort();
    }
    if let Some(mut ch) = ch1.take() {
        finish_upload_if_needed(ch.purpose, &ch.printer_id);
        ch.conn.socket.abort();
    }

    ws_socket.close();
    let _ = ws_socket.flush().await;
}

async fn read_optional_channel(
    slot: &mut Option<ActiveChannel>,
    buf: &mut [u8],
) -> (u16, Result<usize, embassy_net::tcp::Error>) {
    match slot.as_mut() {
        Some(ch) => {
            let cid = ch.channel_id;
            let res = ch.conn.socket.read(buf).await;
            (cid, res)
        }
        None => pending().await,
    }
}

async fn handle_client_message<'a>(
    msg: ClientMessage,
    ws_socket: &mut TcpSocket<'a>,
    sta_stack: Stack<'static>,
    ap_stack: Stack<'static>,
    ch0: &mut Option<ActiveChannel>,
    ch1: &mut Option<ActiveChannel>,
) {
    match msg {
        ClientMessage::ListPrinters => {
            let printers = HUB.lock(|c| c.borrow().snapshot());
            let _ = send_json(ws_socket, &ServerMessage::PrintersSnapshot { printers }).await;
        }
        ClientMessage::RegisterPrinter { printer } => {
            let printers = HUB.lock(|c| {
                let mut hub = c.borrow_mut();
                hub.register_printer(printer);
                hub.snapshot()
            });
            broadcast_json(&ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::RemovePrinter { printer_id } => {
            let printers = HUB.lock(|c| {
                let mut hub = c.borrow_mut();
                hub.remove_printer(&printer_id);
                hub.snapshot()
            });
            broadcast_json(&ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::OpenChannel {
            channel_id,
            printer_id,
            purpose,
            filename,
            total_bytes,
        } => {
            let Some(printer) = HUB.lock(|c| c.borrow().get_printer(&printer_id)) else {
                let _ = send_json(
                    ws_socket,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!("unknown printer '{printer_id}'"),
                    },
                )
                .await;
                return;
            };

            let duplicate = ch0.as_ref().is_some_and(|c| c.channel_id == channel_id)
                || ch1.as_ref().is_some_and(|c| c.channel_id == channel_id);
            if duplicate {
                let _ = send_json(
                    ws_socket,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!("channel {channel_id} is already open"),
                    },
                )
                .await;
                return;
            }

            let target_slot = if ch0.is_none() {
                0
            } else if ch1.is_none() {
                1
            } else {
                let _ = send_json(
                    ws_socket,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: "maximum open channels per client reached".to_string(),
                    },
                )
                .await;
                return;
            };

            let Ok(ipv4) = printer.host.trim().parse::<Ipv4Addr>() else {
                let _ = send_json(
                    ws_socket,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!(
                            "printer host '{}' must be an IPv4 address on ESP32-C6",
                            printer.host
                        ),
                    },
                )
                .await;
                return;
            };

            if purpose == ChannelPurpose::Upload {
                let upload_res = HUB.lock(|c| {
                    c.borrow_mut()
                        .begin_upload(&printer_id, &filename, total_bytes)
                });
                if let Err(message) = upload_res {
                    let _ = send_json(
                        ws_socket,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    )
                    .await;
                    return;
                }
            }

            let printer_stack = if ipv4.octets()[0..3] == AP_SUBNET_PREFIX {
                ap_stack
            } else {
                sta_stack
            };
            let mut conn = OwnedTcpSocket::new(printer_stack, CH_RX_LEN, CH_TX_LEN);
            conn.socket.set_timeout(Some(Duration::from_secs(30)));
            let remote = (ipv4, printer.port);

            match with_timeout(Duration::from_secs(3), conn.socket.connect(remote)).await {
                Ok(Ok(())) => {
                    let active = ActiveChannel {
                        channel_id,
                        printer_id: printer_id.clone(),
                        purpose,
                        conn,
                        bytes_sent: 0,
                        total_bytes,
                        last_percent: 0,
                    };
                    if target_slot == 0 {
                        *ch0 = Some(active);
                    } else {
                        *ch1 = Some(active);
                    }

                    if purpose == ChannelPurpose::Upload {
                        if let Some(updated) = HUB.lock(|c| c.borrow().get_printer(&printer_id)) {
                            broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
                        }
                    }

                    let _ = send_json(
                        ws_socket,
                        &ServerMessage::ChannelOpened {
                            channel_id,
                            printer_id,
                        },
                    )
                    .await;
                }
                Ok(Err(err)) => {
                    let message = format!(
                        "connection failed to {}:{}: {:?}",
                        printer.host, printer.port, err
                    );
                    if let Ok(updated) =
                        HUB.lock(|c| c.borrow_mut().set_error(&printer_id, &message))
                    {
                        broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
                    }
                    let _ = send_json(
                        ws_socket,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    )
                    .await;
                }
                Err(_) => {
                    conn.socket.abort();
                    let message =
                        format!("connection timed out to {}:{}", printer.host, printer.port);
                    if let Ok(updated) =
                        HUB.lock(|c| c.borrow_mut().set_error(&printer_id, &message))
                    {
                        broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
                    }
                    let _ = send_json(
                        ws_socket,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    )
                    .await;
                }
            }
        }
        ClientMessage::CloseChannel { channel_id } => {
            let taken = if ch0.as_ref().is_some_and(|c| c.channel_id == channel_id) {
                ch0.take()
            } else if ch1.as_ref().is_some_and(|c| c.channel_id == channel_id) {
                ch1.take()
            } else {
                None
            };

            if let Some(ch) = taken {
                teardown_channel(ch, ws_socket, "closed by client").await;
            } else {
                let _ = send_json(
                    ws_socket,
                    &ServerMessage::ChannelClosed {
                        channel_id,
                        reason: "channel already closed".to_string(),
                    },
                )
                .await;
            }
        }
        ClientMessage::ReportStatus {
            printer_id,
            machine_status,
            current_file,
            nozzle_temp,
            nozzle_target,
            nozzle_temp_t1,
            nozzle_target_t1,
            bed_temp,
            bed_target,
            progress_bytes,
            total_bytes,
            done_needs_clear,
            error,
        } => {
            let res = HUB.lock(|c| {
                c.borrow_mut().apply_status_report_with_t1(
                    &printer_id,
                    &machine_status,
                    &current_file,
                    nozzle_temp,
                    nozzle_target,
                    nozzle_temp_t1,
                    nozzle_target_t1,
                    bed_temp,
                    bed_target,
                    progress_bytes,
                    total_bytes,
                    done_needs_clear,
                    error.as_deref(),
                )
            });
            match res {
                Ok(printer) => broadcast_json(&ServerMessage::PrinterStatus { printer }),
                Err(message) => {
                    let _ = send_json(ws_socket, &ServerMessage::Error { message }).await;
                }
            }
        }
        ClientMessage::ClearBed { printer_id } => {
            let res = HUB.lock(|c| c.borrow_mut().clear_bed(&printer_id));
            match res {
                Ok(printer) => broadcast_json(&ServerMessage::PrinterStatus { printer }),
                Err(message) => {
                    let _ = send_json(ws_socket, &ServerMessage::Error { message }).await;
                }
            }
        }
        ClientMessage::ClearError { printer_id } => {
            let res = HUB.lock(|c| c.borrow_mut().clear_error(&printer_id));
            match res {
                Ok(printer) => broadcast_json(&ServerMessage::PrinterStatus { printer }),
                Err(message) => {
                    let _ = send_json(ws_socket, &ServerMessage::Error { message }).await;
                }
            }
        }
    }
}

async fn handle_binary_write(
    channel_id: u16,
    payload: &[u8],
    ws_socket: &mut TcpSocket<'_>,
    ch0: &mut Option<ActiveChannel>,
    ch1: &mut Option<ActiveChannel>,
) {
    let slot = if ch0.as_ref().is_some_and(|c| c.channel_id == channel_id) {
        0
    } else if ch1.as_ref().is_some_and(|c| c.channel_id == channel_id) {
        1
    } else {
        let _ = send_json(
            ws_socket,
            &ServerMessage::ChannelError {
                channel_id,
                message: format!("unknown channel {channel_id}"),
            },
        )
        .await;
        return;
    };

    let ch = if slot == 0 {
        ch0.as_mut().unwrap()
    } else {
        ch1.as_mut().unwrap()
    };

    if write_all_tcp(&mut ch.conn.socket, payload).await.is_err() {
        let failed = if slot == 0 { ch0.take() } else { ch1.take() }.unwrap();
        let printer_id = failed.printer_id.clone();
        drop(failed);

        let msg = "printer socket write failed".to_string();
        if let Ok(updated) = HUB.lock(|c| c.borrow_mut().set_error(&printer_id, &msg)) {
            broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
        }
        let _ = send_json(
            ws_socket,
            &ServerMessage::ChannelError {
                channel_id,
                message: msg,
            },
        )
        .await;
        return;
    }

    if ch.purpose == ChannelPurpose::Upload {
        ch.bytes_sent = ch.bytes_sent.saturating_add(payload.len() as u64);
        let updated = HUB.lock(|c| {
            c.borrow_mut()
                .record_upload_progress(&ch.printer_id, ch.bytes_sent, ch.total_bytes)
        });
        if let Some(updated) = updated {
            let new_percent = match updated.phase {
                PrinterPhase::Uploading { percent, .. } => percent,
                _ => ch.last_percent,
            };
            if new_percent != ch.last_percent
                || (ch.total_bytes > 0 && ch.bytes_sent >= ch.total_bytes)
            {
                ch.last_percent = new_percent;
                broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
            }
        }
    }
}

async fn teardown_channel(mut ch: ActiveChannel, ws_socket: &mut TcpSocket<'_>, reason: &str) {
    ch.conn.socket.close();
    let _ = ch.conn.socket.flush().await;
    finish_upload_if_needed(ch.purpose, &ch.printer_id);
    let _ = send_json(
        ws_socket,
        &ServerMessage::ChannelClosed {
            channel_id: ch.channel_id,
            reason: reason.to_string(),
        },
    )
    .await;
}

fn finish_upload_if_needed(purpose: ChannelPurpose, printer_id: &str) {
    if purpose == ChannelPurpose::Upload {
        if let Some(updated) = HUB.lock(|c| c.borrow_mut().finish_upload(printer_id)) {
            broadcast_json(&ServerMessage::PrinterStatus { printer: updated });
        }
    }
}

async fn write_all_tcp(socket: &mut TcpSocket<'_>, mut data: &[u8]) -> Result<(), ()> {
    while !data.is_empty() {
        match socket.write(data).await {
            Ok(0) | Err(_) => return Err(()),
            Ok(n) => data = &data[n..],
        }
    }
    Ok(())
}

async fn send_json(ws_socket: &mut TcpSocket<'_>, msg: &ServerMessage) -> Result<(), ()> {
    let Ok(json) = serde_json::to_vec(msg) else {
        return Ok(());
    };
    let frame = encode_frame(WsOpcode::Text, &json, None);
    write_all_tcp(ws_socket, &frame).await
}

fn broadcast_json(msg: &ServerMessage) {
    if let Ok(json) = serde_json::to_vec(msg) {
        let frame = encode_frame(WsOpcode::Text, &json, None);
        BROADCAST.publish_immediate(frame);
    }
}
