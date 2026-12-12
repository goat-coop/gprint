//! Standard-library host HTTP + WebSocket proxy server for development and testing.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::http::{
    build_http_headers, build_http_response, build_ws_handshake_response, mime_type_for_path,
    HttpRequest,
};
use crate::state::{
    decode_channel_frame, encode_channel_frame, ChannelPurpose, ClientMessage, PrinterEntry,
    PrinterPhase, ProxyStateHub, ServerMessage,
};
use crate::ws::{decode_frame_limited, encode_frame, WsOpcode, MAX_CLIENT_PAYLOAD};

type ClientRegistry = Arc<Mutex<Vec<(u64, mpsc::Sender<Vec<u8>>)>>>;

struct OpenChannel {
    printer_id: String,
    purpose: ChannelPurpose,
    writer: TcpStream,
    closed: Arc<AtomicBool>,
    bytes_sent: u64,
    total_bytes: u64,
    last_percent: u8,
}

/// Running host proxy server handle. Call [`ProxyServerHandle::shutdown`] to stop cleanly.
pub struct ProxyServerHandle {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl ProxyServerHandle {
    /// Returns the local socket address the server is bound to.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Signals the server to stop and waits for the accept loop to exit.
    pub fn shutdown(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ProxyServerHandle {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Host HTTP + WebSocket proxy server serving static assets and printer channels.
pub struct ProxyServer;

impl ProxyServer {
    /// Starts the HTTP + WebSocket proxy server on `bind_addr`.
    pub fn start(
        bind_addr: &str,
        web_dir: PathBuf,
        wasm_path: PathBuf,
        initial_printers: Vec<PrinterEntry>,
    ) -> io::Result<ProxyServerHandle> {
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let hub = Arc::new(Mutex::new(ProxyStateHub::with_printers(initial_printers)));
        let clients: ClientRegistry = Arc::new(Mutex::new(Vec::new()));
        let next_client_id = Arc::new(AtomicU64::new(1));

        let shutdown_clone = Arc::clone(&shutdown);
        let accept_thread = thread::spawn(move || {
            let mut client_handles: Vec<JoinHandle<()>> = Vec::new();
            while !shutdown_clone.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let cid = next_client_id.fetch_add(1, Ordering::Relaxed);
                        let hub = Arc::clone(&hub);
                        let clients = Arc::clone(&clients);
                        let web_dir = web_dir.clone();
                        let wasm_path = wasm_path.clone();
                        let shutdown_flag = Arc::clone(&shutdown_clone);
                        let handle = thread::spawn(move || {
                            handle_connection(
                                cid,
                                stream,
                                &web_dir,
                                &wasm_path,
                                &hub,
                                &clients,
                                &shutdown_flag,
                            );
                        });
                        client_handles.push(handle);
                        client_handles.retain(|h| !h.is_finished());
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            for handle in client_handles {
                let _ = handle.join();
            }
        });

        Ok(ProxyServerHandle {
            addr,
            shutdown,
            accept_thread: Some(accept_thread),
        })
    }
}

fn handle_connection(
    client_id: u64,
    mut stream: TcpStream,
    web_dir: &Path,
    wasm_path: &Path,
    hub: &Arc<Mutex<ProxyStateHub>>,
    clients: &ClientRegistry,
    shutdown: &Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 4096];

    let req = loop {
        match HttpRequest::parse(&buf) {
            Ok(Some(req)) => break req,
            Ok(None) => {
                if buf.len() > 32 * 1024 || shutdown.load(Ordering::Acquire) {
                    return;
                }
                match stream.read(&mut tmp) {
                    Ok(0) => return,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut =>
                    {
                        continue;
                    }
                    Err(_) => return,
                }
            }
            Err(_) => {
                let resp = build_http_response(
                    400,
                    "Bad Request",
                    "text/plain; charset=utf-8",
                    b"Bad Request",
                );
                let _ = stream.write_all(&resp);
                return;
            }
        }
    };

    let clean_path = req.path.split(['?', '#']).next().unwrap_or("/");
    if req.is_websocket_upgrade && clean_path == "/ws" {
        let Some(sec_key) = req.sec_websocket_key.as_deref() else {
            let resp = build_http_response(
                400,
                "Bad Request",
                "text/plain; charset=utf-8",
                b"Missing Sec-WebSocket-Key",
            );
            let _ = stream.write_all(&resp);
            return;
        };

        let handshake = build_ws_handshake_response(sec_key);
        if stream.write_all(&handshake).is_err() || stream.flush().is_err() {
            return;
        }

        let leftover = buf[req.header_end..].to_vec();
        run_ws_session(client_id, stream, leftover, hub, clients, shutdown);
    } else {
        serve_static_http(&mut stream, clean_path, web_dir, wasm_path);
    }
}

fn serve_static_http(stream: &mut TcpStream, clean_path: &str, web_dir: &Path, wasm_path: &Path) {
    let target_file = if clean_path == "/" {
        Some(web_dir.join("index.html"))
    } else if clean_path == "/gslicer.wasm" {
        if wasm_path.is_file() {
            Some(wasm_path.to_path_buf())
        } else {
            Some(web_dir.join("gslicer.wasm"))
        }
    } else {
        resolve_safe_static_path(web_dir, clean_path)
    };

    if let Some(file_path) = target_file {
        if let Ok(mut bytes) = std::fs::read(&file_path) {
            if (clean_path == "/" || clean_path == "/index.html") && !bytes.is_empty() {
                if let Ok(html) = std::str::from_utf8(&bytes) {
                    const BOOT_TAG: &str = "<script type=\"module\" src=\"/boot.js\"></script>";
                    if html.contains(BOOT_TAG) && !html.contains("GSLICER_CONFIG") {
                        let injected = html.replacen(
                            BOOT_TAG,
                            &format!(
                                "<script>window.GSLICER_CONFIG={{proxy:true}};</script>\n    {BOOT_TAG}"
                            ),
                            1,
                        );
                        bytes = injected.into_bytes();
                    }
                }
            }
            let mime = if clean_path == "/" {
                "text/html; charset=utf-8"
            } else {
                mime_type_for_path(clean_path)
            };
            let headers = build_http_headers(200, "OK", mime, bytes.len(), None);
            if stream.write_all(&headers).is_ok() {
                let _ = stream.write_all(&bytes);
            }
            return;
        }
    }

    let wasm_available =
        crate::assets::has_wasm() || wasm_path.is_file() || web_dir.join("gslicer.wasm").is_file();
    if let Some(asset) = crate::assets::lookup_with_wasm(clean_path, wasm_available) {
        let headers = build_http_headers(
            200,
            "OK",
            asset.content_type,
            asset.bytes.len(),
            asset.gzip.then_some("gzip"),
        );
        if stream.write_all(&headers).is_ok() {
            let _ = stream.write_all(asset.bytes);
        }
        return;
    }

    let resp = build_http_response(404, "Not Found", "text/plain; charset=utf-8", b"Not Found");
    let _ = stream.write_all(&resp);
}

fn resolve_safe_static_path(web_dir: &Path, clean_path: &str) -> Option<PathBuf> {
    let rel = clean_path.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') || rel.contains('\0') {
        return None;
    }

    let base = std::fs::canonicalize(web_dir).ok()?;
    let candidate = std::fs::canonicalize(base.join(rel)).ok()?;
    if candidate.starts_with(&base) && candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn run_ws_session(
    client_id: u64,
    mut stream: TcpStream,
    mut ws_buf: Vec<u8>,
    hub: &Arc<Mutex<ProxyStateHub>>,
    clients: &ClientRegistry,
    shutdown: &Arc<AtomicBool>,
) {
    let Ok(mut writer_stream) = stream.try_clone() else {
        return;
    };
    let (tx, rx) = mpsc::channel::<Vec<u8>>();

    let writer_thread = thread::spawn(move || {
        while let Ok(frame_bytes) = rx.recv() {
            if writer_stream.write_all(&frame_bytes).is_err() || writer_stream.flush().is_err() {
                break;
            }
        }
    });

    {
        let mut reg = clients.lock().unwrap();
        reg.push((client_id, tx.clone()));
    }

    let snapshot = hub.lock().unwrap().snapshot();
    send_json_to(&tx, &ServerMessage::PrintersSnapshot { printers: snapshot });

    let channels: Arc<Mutex<HashMap<u16, OpenChannel>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut relay_handles: Vec<JoinHandle<()>> = Vec::new();
    let mut tmp = [0u8; 4096];

    'session: while !shutdown.load(Ordering::Acquire) {
        loop {
            let (frame, consumed) = match decode_frame_limited(&ws_buf, MAX_CLIENT_PAYLOAD) {
                Ok(Some(decoded)) => decoded,
                Ok(None) => break,
                Err(err) => {
                    let _ = tx.send(encode_frame(
                        WsOpcode::Close,
                        &err.close_code().to_be_bytes(),
                        None,
                    ));
                    break 'session;
                }
            };
            ws_buf.drain(..consumed);
            match frame.opcode {
                WsOpcode::Close => {
                    let _ = tx.send(encode_frame(WsOpcode::Close, &[], None));
                    break 'session;
                }
                WsOpcode::Ping => {
                    let _ = tx.send(encode_frame(WsOpcode::Pong, &frame.payload, None));
                }
                WsOpcode::Text => {
                    if let Ok(text) = core::str::from_utf8(&frame.payload) {
                        match serde_json::from_str::<ClientMessage>(text) {
                            Ok(msg) => {
                                handle_client_message(
                                    msg,
                                    &tx,
                                    hub,
                                    clients,
                                    &channels,
                                    &mut relay_handles,
                                    shutdown,
                                );
                            }
                            Err(err) => {
                                send_json_to(
                                    &tx,
                                    &ServerMessage::Error {
                                        message: format!("invalid control message: {err}"),
                                    },
                                );
                            }
                        }
                    }
                }
                WsOpcode::Binary => {
                    if let Some((channel_id, payload)) = decode_channel_frame(&frame.payload) {
                        handle_binary_channel_write(
                            channel_id, payload, &tx, hub, clients, &channels,
                        );
                    }
                }
                WsOpcode::Continuation | WsOpcode::Pong => {}
            }
        }

        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => ws_buf.extend_from_slice(&tmp[..n]),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                relay_handles.retain(|h| !h.is_finished());
                continue;
            }
            Err(_) => break,
        }
    }

    // Close all open printer channels belonging to this client.
    let drained: Vec<(u16, OpenChannel)> = {
        let mut map = channels.lock().unwrap();
        map.drain().collect()
    };
    for (_cid, ch) in drained {
        ch.closed.store(true, Ordering::Release);
        let _ = ch.writer.shutdown(Shutdown::Both);
        if ch.purpose == ChannelPurpose::Upload {
            if let Some(printer) = hub.lock().unwrap().finish_upload(&ch.printer_id) {
                broadcast_json(clients, &ServerMessage::PrinterStatus { printer });
            }
        }
    }

    for handle in relay_handles {
        let _ = handle.join();
    }

    {
        let mut reg = clients.lock().unwrap();
        reg.retain(|(id, _)| *id != client_id);
    }

    // Let the writer drain queued frames, such as the reply to a Close, before
    // shutting the socket down. Shutting down first can discard them. The
    // writer exits once this last sender is gone. The send timeout applies to
    // the cloned writer stream too, because both handles share one socket. It
    // keeps a client that stopped reading from holding this thread.
    drop(tx);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let _ = writer_thread.join();
    let _ = stream.shutdown(Shutdown::Both);
}

fn handle_client_message(
    msg: ClientMessage,
    tx: &mpsc::Sender<Vec<u8>>,
    hub: &Arc<Mutex<ProxyStateHub>>,
    clients: &ClientRegistry,
    channels: &Arc<Mutex<HashMap<u16, OpenChannel>>>,
    relay_handles: &mut Vec<JoinHandle<()>>,
    shutdown: &Arc<AtomicBool>,
) {
    match msg {
        ClientMessage::ListPrinters => {
            let printers = hub.lock().unwrap().snapshot();
            send_json_to(tx, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::RegisterPrinter { printer } => {
            let printers = {
                let mut h = hub.lock().unwrap();
                h.register_printer(printer);
                h.snapshot()
            };
            broadcast_json(clients, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::RemovePrinter { printer_id } => {
            let printers = {
                let mut h = hub.lock().unwrap();
                h.remove_printer(&printer_id);
                h.snapshot()
            };
            broadcast_json(clients, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::OpenChannel {
            channel_id,
            printer_id,
            purpose,
            filename,
            total_bytes,
        } => {
            let target = hub.lock().unwrap().get_printer(&printer_id);
            let Some(printer) = target else {
                send_json_to(
                    tx,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!("unknown printer '{printer_id}'"),
                    },
                );
                return;
            };

            if channels.lock().unwrap().contains_key(&channel_id) {
                send_json_to(
                    tx,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!("channel {channel_id} is already open"),
                    },
                );
                return;
            }

            if purpose == ChannelPurpose::Upload {
                let res = hub
                    .lock()
                    .unwrap()
                    .begin_upload(&printer_id, &filename, total_bytes);
                if let Err(message) = res {
                    send_json_to(
                        tx,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    );
                    return;
                }
            }

            match connect_printer_tcp(&printer.host, printer.port) {
                Ok(printer_stream) => {
                    let Ok(mut relay_reader) = printer_stream.try_clone() else {
                        if purpose == ChannelPurpose::Upload {
                            let _ = hub.lock().unwrap().finish_upload(&printer_id);
                        }
                        send_json_to(
                            tx,
                            &ServerMessage::ChannelError {
                                channel_id,
                                message: "failed to clone printer TCP stream".to_string(),
                            },
                        );
                        return;
                    };

                    let closed_flag = Arc::new(AtomicBool::new(false));
                    {
                        let mut map = channels.lock().unwrap();
                        map.insert(
                            channel_id,
                            OpenChannel {
                                printer_id: printer_id.clone(),
                                purpose,
                                writer: printer_stream,
                                closed: Arc::clone(&closed_flag),
                                bytes_sent: 0,
                                total_bytes,
                                last_percent: 0,
                            },
                        );
                    }

                    if purpose == ChannelPurpose::Upload {
                        if let Some(updated) = hub.lock().unwrap().get_printer(&printer_id) {
                            broadcast_json(
                                clients,
                                &ServerMessage::PrinterStatus { printer: updated },
                            );
                        }
                    }

                    send_json_to(
                        tx,
                        &ServerMessage::ChannelOpened {
                            channel_id,
                            printer_id: printer_id.clone(),
                        },
                    );

                    let tx_relay = tx.clone();
                    let hub_relay = Arc::clone(hub);
                    let clients_relay = Arc::clone(clients);
                    let channels_relay = Arc::clone(channels);
                    let shutdown_relay = Arc::clone(shutdown);

                    let relay_handle = thread::spawn(move || {
                        let _ = relay_reader.set_read_timeout(Some(Duration::from_millis(50)));
                        let mut buf = [0u8; 4096];
                        let mut reason = "printer disconnected".to_string();

                        while !closed_flag.load(Ordering::Acquire)
                            && !shutdown_relay.load(Ordering::Acquire)
                        {
                            match relay_reader.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    let framed = encode_channel_frame(channel_id, &buf[..n]);
                                    let ws_bytes = encode_frame(WsOpcode::Binary, &framed, None);
                                    if tx_relay.send(ws_bytes).is_err() {
                                        reason = "client disconnected".to_string();
                                        break;
                                    }
                                }
                                Err(e)
                                    if e.kind() == io::ErrorKind::WouldBlock
                                        || e.kind() == io::ErrorKind::TimedOut =>
                                {
                                    continue;
                                }
                                Err(e) => {
                                    reason = format!("printer read error: {e}");
                                    break;
                                }
                            }
                        }

                        let removed = channels_relay.lock().unwrap().remove(&channel_id);
                        if let Some(ch) = removed {
                            if ch.purpose == ChannelPurpose::Upload {
                                if let Some(updated) =
                                    hub_relay.lock().unwrap().finish_upload(&ch.printer_id)
                                {
                                    broadcast_json(
                                        &clients_relay,
                                        &ServerMessage::PrinterStatus { printer: updated },
                                    );
                                }
                            }
                            send_json_to(
                                &tx_relay,
                                &ServerMessage::ChannelClosed { channel_id, reason },
                            );
                        }
                    });
                    relay_handles.push(relay_handle);
                }
                Err(err) => {
                    let message = format!(
                        "connection failed to {}:{}: {err}",
                        printer.host, printer.port
                    );
                    if let Ok(updated) = hub.lock().unwrap().set_error(&printer_id, &message) {
                        broadcast_json(clients, &ServerMessage::PrinterStatus { printer: updated });
                    }
                    send_json_to(
                        tx,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    );
                }
            }
        }
        ClientMessage::CloseChannel { channel_id } => {
            let removed = channels.lock().unwrap().remove(&channel_id);
            if let Some(ch) = removed {
                ch.closed.store(true, Ordering::Release);
                let _ = ch.writer.shutdown(Shutdown::Both);
                if ch.purpose == ChannelPurpose::Upload {
                    if let Some(updated) = hub.lock().unwrap().finish_upload(&ch.printer_id) {
                        broadcast_json(clients, &ServerMessage::PrinterStatus { printer: updated });
                    }
                }
                send_json_to(
                    tx,
                    &ServerMessage::ChannelClosed {
                        channel_id,
                        reason: "closed by client".to_string(),
                    },
                );
            } else {
                send_json_to(
                    tx,
                    &ServerMessage::ChannelClosed {
                        channel_id,
                        reason: "channel already closed".to_string(),
                    },
                );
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
            let res = hub.lock().unwrap().apply_status_report_with_t1(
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
            );
            match res {
                Ok(printer) => broadcast_json(clients, &ServerMessage::PrinterStatus { printer }),
                Err(message) => send_json_to(tx, &ServerMessage::Error { message }),
            }
        }
        ClientMessage::ClearBed { printer_id } => {
            match hub.lock().unwrap().clear_bed(&printer_id) {
                Ok(printer) => broadcast_json(clients, &ServerMessage::PrinterStatus { printer }),
                Err(message) => send_json_to(tx, &ServerMessage::Error { message }),
            }
        }
        ClientMessage::ClearError { printer_id } => {
            match hub.lock().unwrap().clear_error(&printer_id) {
                Ok(printer) => broadcast_json(clients, &ServerMessage::PrinterStatus { printer }),
                Err(message) => send_json_to(tx, &ServerMessage::Error { message }),
            }
        }
    }
}

fn handle_binary_channel_write(
    channel_id: u16,
    payload: &[u8],
    tx: &mpsc::Sender<Vec<u8>>,
    hub: &Arc<Mutex<ProxyStateHub>>,
    clients: &ClientRegistry,
    channels: &Arc<Mutex<HashMap<u16, OpenChannel>>>,
) {
    let write_res = {
        let mut map = channels.lock().unwrap();
        let Some(ch) = map.get_mut(&channel_id) else {
            send_json_to(
                tx,
                &ServerMessage::ChannelError {
                    channel_id,
                    message: format!("unknown channel {channel_id}"),
                },
            );
            return;
        };

        let res = ch.writer.write_all(payload).and_then(|_| ch.writer.flush());
        if res.is_ok() && ch.purpose == ChannelPurpose::Upload {
            ch.bytes_sent = ch.bytes_sent.saturating_add(payload.len() as u64);
            Some((
                ch.printer_id.clone(),
                ch.bytes_sent,
                ch.total_bytes,
                ch.last_percent,
                true,
            ))
        } else {
            res.err().map(|_e| (ch.printer_id.clone(), 0, 0, 0, false))
        }
    };

    match write_res {
        None => {}
        Some((printer_id, bytes_sent, total_bytes, prev_percent, true)) => {
            if let Some(updated) =
                hub.lock()
                    .unwrap()
                    .record_upload_progress(&printer_id, bytes_sent, total_bytes)
            {
                let new_percent = match updated.phase {
                    PrinterPhase::Uploading { percent, .. } => percent,
                    _ => prev_percent,
                };
                if new_percent != prev_percent || (total_bytes > 0 && bytes_sent >= total_bytes) {
                    if let Some(ch) = channels.lock().unwrap().get_mut(&channel_id) {
                        ch.last_percent = new_percent;
                    }
                    broadcast_json(clients, &ServerMessage::PrinterStatus { printer: updated });
                }
            }
        }
        Some((printer_id, _, _, _, false)) => {
            if let Some(ch) = channels.lock().unwrap().remove(&channel_id) {
                ch.closed.store(true, Ordering::Release);
                let _ = ch.writer.shutdown(Shutdown::Both);
            }
            let msg = "printer socket write failed".to_string();
            if let Ok(updated) = hub.lock().unwrap().set_error(&printer_id, &msg) {
                broadcast_json(clients, &ServerMessage::PrinterStatus { printer: updated });
            }
            send_json_to(
                tx,
                &ServerMessage::ChannelError {
                    channel_id,
                    message: msg,
                },
            );
        }
    }
}

fn connect_printer_tcp(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut addrs = (host, port).to_socket_addrs()?;
    let addr = addrs
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no resolved address"))?;
    TcpStream::connect_timeout(&addr, Duration::from_secs(3))
}

fn send_json_to(tx: &mpsc::Sender<Vec<u8>>, msg: &ServerMessage) {
    if let Ok(json) = serde_json::to_vec(msg) {
        let frame = encode_frame(WsOpcode::Text, &json, None);
        let _ = tx.send(frame);
    }
}

fn broadcast_json(clients: &ClientRegistry, msg: &ServerMessage) {
    let Ok(json) = serde_json::to_vec(msg) else {
        return;
    };
    let frame = encode_frame(WsOpcode::Text, &json, None);
    let senders: Vec<mpsc::Sender<Vec<u8>>> = {
        let reg = clients.lock().unwrap();
        reg.iter().map(|(_, tx)| tx.clone()).collect()
    };
    for tx in senders {
        let _ = tx.send(frame.clone());
    }
}
