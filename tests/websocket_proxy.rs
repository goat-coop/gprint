#![cfg(feature = "host")]

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use gprint::host_server::ProxyServer;
use gprint::state::{
    decode_channel_frame, encode_channel_frame, ChannelPurpose, ClientMessage, PrinterEntry,
    PrinterPhase, ServerMessage,
};
use gprint::ws::{decode_frame, encode_frame, WsFrame, WsOpcode};

struct TempAssets {
    root: PathBuf,
    web_dir: PathBuf,
    wasm_path: PathBuf,
}

impl TempAssets {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("gprint_test_{name}_{}", std::process::id()));
        let web_dir = root.join("web");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&web_dir).unwrap();
        std::fs::write(
            web_dir.join("index.html"),
            b"<html><body>GSlicer</body></html>",
        )
        .unwrap();
        std::fs::write(web_dir.join("app.js"), b"console.log('gslicer');").unwrap();
        let wasm_path = root.join("gslicer.wasm");
        std::fs::write(&wasm_path, b"\x00asm\x01\x00\x00\x00").unwrap();
        Self {
            root,
            web_dir,
            wasm_path,
        }
    }
}

impl Drop for TempAssets {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct TestWsClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl TestWsClient {
    fn connect(addr: SocketAddr) -> Self {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let req = format!(
            "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();

        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0, "EOF during WS handshake");
            buf.extend_from_slice(&tmp[..n]);
        };

        let head = std::str::from_utf8(&buf[..header_end]).unwrap();
        assert!(head.starts_with("HTTP/1.1 101 Switching Protocols"));
        assert!(head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        buf.drain(..header_end);

        Self { stream, buf }
    }

    fn send_json(&mut self, msg: &ClientMessage) {
        let json = serde_json::to_vec(msg).unwrap();
        let frame = encode_frame(WsOpcode::Text, &json, Some([0x11, 0x22, 0x33, 0x44]));
        self.stream.write_all(&frame).unwrap();
        self.stream.flush().unwrap();
    }

    fn send_binary(&mut self, data: &[u8]) {
        let frame = encode_frame(WsOpcode::Binary, data, Some([0x55, 0x66, 0x77, 0x88]));
        self.stream.write_all(&frame).unwrap();
        self.stream.flush().unwrap();
    }

    fn recv_frame(&mut self) -> WsFrame {
        let mut tmp = [0u8; 4096];
        loop {
            if let Some((frame, consumed)) = decode_frame(&self.buf).unwrap() {
                self.buf.drain(..consumed);
                return frame;
            }
            let n = self.stream.read(&mut tmp).unwrap();
            assert!(n > 0, "unexpected EOF waiting for WS frame");
            self.buf.extend_from_slice(&tmp[..n]);
        }
    }

    fn recv_json(&mut self) -> ServerMessage {
        loop {
            let frame = self.recv_frame();
            if frame.opcode == WsOpcode::Text {
                return serde_json::from_slice(&frame.payload).unwrap();
            }
        }
    }

    fn recv_binary(&mut self) -> WsFrame {
        loop {
            let frame = self.recv_frame();
            if frame.opcode == WsOpcode::Binary {
                return frame;
            }
        }
    }

    fn recv_json_matching<F>(&mut self, mut pred: F) -> ServerMessage
    where
        F: FnMut(&ServerMessage) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let msg = self.recv_json();
            if pred(&msg) {
                return msg;
            }
        }
        panic!("timed out waiting for matching ServerMessage");
    }
}

fn sample_printer(id: &str, host: &str, port: u16) -> PrinterEntry {
    PrinterEntry {
        id: id.into(),
        name: "FlashForge Adv3".into(),
        model: "Adventurer 3 Lite".into(),
        driver_id: "flashforge".into(),
        host: host.into(),
        port,
        phase: PrinterPhase::Ready,
        nozzle_temp: 0,
        nozzle_target: 0,
        nozzle_temp_t1: 0,
        nozzle_target_t1: 0,
        bed_temp: 0,
        bed_target: 0,
        active_file: String::new(),
    }
}

fn http_get(addr: SocketAddr, path: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("missing HTTP header terminator");
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let body = raw[split + 4..].to_vec();
    (head, body)
}

#[test]
fn static_http_serving_and_404() {
    let assets = TempAssets::new("static_http");
    let server = ProxyServer::start(
        "127.0.0.1:0",
        assets.web_dir.clone(),
        assets.wasm_path.clone(),
        Vec::new(),
    )
    .unwrap();
    let addr = server.addr();

    let (head_root, body_root) = http_get(addr, "/");
    assert!(head_root.starts_with("HTTP/1.1 200 OK"));
    assert!(head_root.contains("text/html"));
    assert_eq!(body_root, b"<html><body>GSlicer</body></html>");

    let (head_wasm, body_wasm) = http_get(addr, "/gslicer.wasm");
    assert!(head_wasm.starts_with("HTTP/1.1 200 OK"));
    assert!(head_wasm.contains("application/wasm"));
    assert_eq!(body_wasm, b"\x00asm\x01\x00\x00\x00");

    let (head_missing, _) = http_get(addr, "/missing");
    assert!(head_missing.starts_with("HTTP/1.1 404 Not Found"));

    let (head_traversal, _) = http_get(addr, "/../gslicer.wasm");
    assert!(head_traversal.starts_with("HTTP/1.1 404 Not Found"));

    // Removing the disk index selects the embedded GSlicer client for --wasm.
    std::fs::remove_file(assets.web_dir.join("index.html")).unwrap();
    let (_, body) = http_get(addr, "/");
    assert_eq!(body, gprint::assets::EMBEDDED_INDEX);

    // With no external or embedded client, the standalone bridge has its own page.
    std::fs::remove_file(&assets.wasm_path).unwrap();
    let (_, body) = http_get(addr, "/");
    assert_eq!(body, gprint::assets::lookup("/").unwrap().bytes);
    if gprint::assets::REMOTE_ASSETS {
        let html_bytes = if gprint::assets::EMBEDDED_INDEX_GZIP {
            let mut child = std::process::Command::new("gzip")
                .arg("-dc")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("spawn gzip -dc");
            child.stdin.take().unwrap().write_all(&body).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "gzip -dc failed");
            out.stdout
        } else {
            body.clone()
        };
        let html = std::str::from_utf8(&html_bytes).unwrap();
        assert!(html.contains("GSLICER_CONFIG"));
        assert!(html.contains("fetch("));
    } else if !gprint::assets::has_wasm() {
        assert!(std::str::from_utf8(&body)
            .unwrap()
            .contains("<title>GPrint</title>"));
    }

    for (path, mime) in [
        ("/boot.js", "application/javascript"),
        ("/style.css", "text/css"),
        ("/assets/goat.svg", "image/svg+xml"),
    ] {
        let (head, body) = http_get(addr, path);
        if gprint::assets::REMOTE_ASSETS {
            assert!(head.starts_with("HTTP/1.1 404 Not Found"));
        } else {
            assert!(head.starts_with("HTTP/1.1 200 OK"));
            assert!(head.contains(mime));
            assert!(!body.is_empty());
        }
    }

    server.shutdown();
}

#[test]
fn multi_client_broadcast_and_flashforge_upload_lifecycle() {
    let assets = TempAssets::new("ff_lifecycle");

    // Start mock FlashForge V2.1 TCP loopback server.
    let printer_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    printer_listener.set_nonblocking(true).unwrap();
    let printer_port = printer_listener.local_addr().unwrap().port();
    let stop_printer = Arc::new(AtomicBool::new(false));
    let stop_printer_clone = Arc::clone(&stop_printer);
    let received_payload = Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let received_payload_clone = Arc::clone(&received_payload);

    let printer_thread = thread::spawn(move || {
        while !stop_printer_clone.load(Ordering::Acquire) {
            match printer_listener.accept() {
                Ok((mut conn, _)) => {
                    let _ = conn.set_read_timeout(Some(Duration::from_millis(50)));
                    let mut buf = [0u8; 2048];
                    let mut in_m28 = false;
                    while !stop_printer_clone.load(Ordering::Acquire) {
                        match conn.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                let chunk = &buf[..n];
                                received_payload_clone
                                    .lock()
                                    .unwrap()
                                    .extend_from_slice(chunk);
                                if chunk.windows(5).any(|w| w == b"~M601") {
                                    let _ = conn.write_all(b"CMD M601 Received.\r\nok\r\n");
                                } else if chunk.windows(4).any(|w| w == b"~M28") {
                                    in_m28 = true;
                                    let _ = conn.write_all(b"CMD M28 Received.\r\nok\r\n");
                                } else if chunk.windows(4).any(|w| w == b"~M29") {
                                    in_m28 = false;
                                    let _ = conn.write_all(b"CMD M29 Received.\r\nok\r\n");
                                } else if chunk.windows(5).any(|w| w == b"~M602") {
                                    let _ = conn.write_all(b"CMD M602 Received.\r\nok\r\n");
                                } else if !in_m28 {
                                    let _ = conn.write_all(b"ok\r\n");
                                }
                            }
                            Err(e)
                                if e.kind() == io::ErrorKind::WouldBlock
                                    || e.kind() == io::ErrorKind::TimedOut =>
                            {
                                continue
                            }
                            Err(_) => break,
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let server = ProxyServer::start(
        "127.0.0.1:0",
        assets.web_dir.clone(),
        assets.wasm_path.clone(),
        vec![sample_printer("ff1", "127.0.0.1", printer_port)],
    )
    .unwrap();
    let addr = server.addr();

    let mut client1 = TestWsClient::connect(addr);
    let mut client2 = TestWsClient::connect(addr);

    assert!(matches!(
        client1.recv_json(),
        ServerMessage::PrintersSnapshot { printers } if printers.len() == 1
    ));
    assert!(matches!(
        client2.recv_json(),
        ServerMessage::PrintersSnapshot { printers } if printers.len() == 1
    ));

    // Client 1 opens an upload channel for a 100-byte job.
    client1.send_json(&ClientMessage::OpenChannel {
        channel_id: 1,
        printer_id: "ff1".into(),
        purpose: ChannelPurpose::Upload,
        filename: "benchy.gx".into(),
        total_bytes: 100,
    });

    let opened = client1.recv_json_matching(|m| matches!(m, ServerMessage::ChannelOpened { .. }));
    assert!(matches!(
        opened,
        ServerMessage::ChannelOpened { channel_id: 1, .. }
    ));

    // Client 2 observes initial uploading state (0%).
    let c2_up0 = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Uploading { .. },
                    ..
                }
            }
        )
    });
    assert!(matches!(
        c2_up0,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Uploading { percent: 0, .. },
                ..
            }
        }
    ));

    // Client 1 streams FlashForge V2.1 commands and payload chunks.
    client1.send_binary(&encode_channel_frame(1, b"~M601 S1\r\n"));
    let reply = client1.recv_binary();
    assert_eq!(reply.opcode, WsOpcode::Binary);
    let (cid, payload) = decode_channel_frame(&reply.payload).unwrap();
    assert_eq!(cid, 1);
    assert!(payload.starts_with(b"CMD M601"));

    client1.send_binary(&encode_channel_frame(1, b"~M28 100 0:/user/benchy.gx\r\n"));
    let _ = client1.recv_binary();

    client1.send_binary(&encode_channel_frame(1, &[0xAA; 50]));
    client1.send_binary(&encode_channel_frame(1, &[0xBB; 50]));
    client1.send_binary(&encode_channel_frame(1, b"~M29\r\n"));
    let _ = client1.recv_binary();
    client1.send_binary(&encode_channel_frame(1, b"~M602\r\n"));
    let _ = client1.recv_binary();

    // Client 2 observes non-zero upload percent.
    let c2_up_progress = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Uploading { percent, .. },
                    ..
                }
            } if *percent > 0
        )
    });
    assert!(matches!(
        c2_up_progress,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Uploading { percent, .. },
                ..
            }
        } if percent > 0
    ));

    // Client 1 reports printer is now BUILDING_FROM_SD (50%).
    client1.send_json(&ClientMessage::ReportStatus {
        printer_id: "ff1".into(),
        machine_status: "BUILDING_FROM_SD".into(),
        current_file: "benchy.gx".into(),
        nozzle_temp: 210,
        nozzle_target: 210,
        nozzle_temp_t1: 0,
        nozzle_target_t1: 0,
        bed_temp: 50,
        bed_target: 50,
        progress_bytes: 50,
        total_bytes: 100,
        done_needs_clear: false,
        error: None,
    });

    let c2_printing = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Printing { percent: 50, .. },
                    ..
                }
            }
        )
    });
    assert!(matches!(
        c2_printing,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Printing { percent: 50, .. },
                ..
            }
        }
    ));

    // Close upload channel now that print started; Printing state must stay intact.
    client1.send_json(&ClientMessage::CloseChannel { channel_id: 1 });
    let _ = client1.recv_json_matching(|m| matches!(m, ServerMessage::ChannelClosed { .. }));

    // Client 1 polls firmware and reports READY -> transitions to DoneNeedsClear.
    client1.send_json(&ClientMessage::ReportStatus {
        printer_id: "ff1".into(),
        machine_status: "READY".into(),
        current_file: "benchy.gx".into(),
        nozzle_temp: 30,
        nozzle_target: 0,
        nozzle_temp_t1: 0,
        nozzle_target_t1: 0,
        bed_temp: 28,
        bed_target: 0,
        progress_bytes: 100,
        total_bytes: 100,
        done_needs_clear: false,
        error: None,
    });

    let c2_done1 = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::DoneNeedsClear { .. },
                    ..
                }
            }
        )
    });
    assert!(matches!(
        c2_done1,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::DoneNeedsClear { .. },
                ..
            }
        }
    ));

    // Subsequent READY poll must preserve DoneNeedsClear.
    client1.send_json(&ClientMessage::ReportStatus {
        printer_id: "ff1".into(),
        machine_status: "READY".into(),
        current_file: String::new(),
        nozzle_temp: 25,
        nozzle_target: 0,
        nozzle_temp_t1: 0,
        nozzle_target_t1: 0,
        bed_temp: 25,
        bed_target: 0,
        progress_bytes: 0,
        total_bytes: 0,
        done_needs_clear: false,
        error: None,
    });

    let c2_done2 = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    nozzle_temp: 25,
                    phase: PrinterPhase::DoneNeedsClear { .. },
                    ..
                }
            }
        )
    });
    assert!(matches!(
        c2_done2,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::DoneNeedsClear { .. },
                ..
            }
        }
    ));

    // Client 2 clears the bed -> both clients observe Ready.
    client2.send_json(&ClientMessage::ClearBed {
        printer_id: "ff1".into(),
    });

    let c1_ready = client1.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Ready,
                    ..
                }
            }
        )
    });
    let c2_ready = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Ready,
                    ..
                }
            }
        )
    });
    assert!(matches!(
        c1_ready,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Ready,
                ..
            }
        }
    ));
    assert!(matches!(
        c2_ready,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Ready,
                ..
            }
        }
    ));

    // Verify mock printer received payload bytes.
    let rx = received_payload.lock().unwrap();
    assert!(rx.windows(50).any(|w| w == [0xAA; 50]));
    assert!(rx.windows(50).any(|w| w == [0xBB; 50]));

    stop_printer.store(true, Ordering::Release);
    drop(client1);
    drop(client2);
    server.shutdown();
    let _ = printer_thread.join();
}

#[test]
fn connection_failure_broadcasts_error_and_clear_error_resets_ready() {
    let assets = TempAssets::new("conn_fail");

    // Pick a closed port by binding and immediately dropping the listener.
    let closed_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };

    let server = ProxyServer::start(
        "127.0.0.1:0",
        assets.web_dir.clone(),
        assets.wasm_path.clone(),
        vec![sample_printer("ff-dead", "127.0.0.1", closed_port)],
    )
    .unwrap();
    let addr = server.addr();

    let mut client1 = TestWsClient::connect(addr);
    let mut client2 = TestWsClient::connect(addr);
    let _ = client1.recv_json();
    let _ = client2.recv_json();

    client1.send_json(&ClientMessage::OpenChannel {
        channel_id: 9,
        printer_id: "ff-dead".into(),
        purpose: ChannelPurpose::Control,
        filename: String::new(),
        total_bytes: 0,
    });

    let c1_err = client1.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Error { .. },
                    ..
                }
            }
        )
    });
    let c2_err = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Error { .. },
                    ..
                }
            }
        )
    });

    match c1_err {
        ServerMessage::PrinterStatus {
            printer:
                PrinterEntry {
                    phase: PrinterPhase::Error { message },
                    ..
                },
        } => assert!(!message.is_empty()),
        other => panic!("expected Error status, got {other:?}"),
    }
    assert!(matches!(
        c2_err,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Error { .. },
                ..
            }
        }
    ));

    // ClearError resets printer back to Ready for all clients.
    client2.send_json(&ClientMessage::ClearError {
        printer_id: "ff-dead".into(),
    });

    let c1_ready = client1.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Ready,
                    ..
                }
            }
        )
    });
    let c2_ready = client2.recv_json_matching(|m| {
        matches!(
            m,
            ServerMessage::PrinterStatus {
                printer: PrinterEntry {
                    phase: PrinterPhase::Ready,
                    ..
                }
            }
        )
    });

    assert!(matches!(
        c1_ready,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Ready,
                ..
            }
        }
    ));
    assert!(matches!(
        c2_ready,
        ServerMessage::PrinterStatus {
            printer: PrinterEntry {
                phase: PrinterPhase::Ready,
                ..
            }
        }
    ));

    drop(client1);
    drop(client2);
    server.shutdown();
}

#[test]
fn oversized_frame_closes_session_with_1009() {
    let assets = TempAssets::new("oversized");
    let server = ProxyServer::start(
        "127.0.0.1:0",
        assets.web_dir.clone(),
        assets.wasm_path.clone(),
        Vec::new(),
    )
    .unwrap();

    let mut client = TestWsClient::connect(server.addr());
    let _ = client.recv_json();

    // A masked binary frame header claiming a 1 MiB payload. The bridge must reject
    // it from the header alone instead of buffering until memory runs out.
    let mut header = vec![0x82, 0x80 | 127];
    header.extend_from_slice(&(1u64 << 20).to_be_bytes());
    header.extend_from_slice(&[1, 2, 3, 4]);
    client.stream.write_all(&header).unwrap();
    client.stream.flush().unwrap();

    let close = client.recv_frame();
    assert_eq!(close.opcode, WsOpcode::Close);
    assert_eq!(close.payload, 1009u16.to_be_bytes());

    let mut tmp = [0u8; 64];
    match client.stream.read(&mut tmp) {
        Ok(0) => {}
        Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {}
        other => panic!("expected the bridge to drop the connection, got {other:?}"),
    }
}
