//! FreeRTOS & LwIP C FFI integration for ESP-IDF / embedded targets.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int, c_uint, c_void, CStr};
use core::ops::{Deref, DerefMut};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::http::{
    build_http_headers, build_http_response, build_ws_handshake_response, HttpRequest,
};
use crate::state::{
    decode_channel_frame, encode_channel_frame, ChannelPurpose, ClientMessage, NewPrinterConfig,
    PrinterEntry, ProxyStateHub, ServerMessage,
};
use crate::transport::{ByteStream, TcpConnector, TransportError};
use crate::ws::{decode_frame_limited, encode_frame, WsOpcode, MAX_CLIENT_PAYLOAD};

const AF_INET: c_int = 2;
const SOCK_STREAM: c_int = 1;
const IPPROTO_TCP: c_int = 6;
const SOL_SOCKET: c_int = 0xfff;
const SO_REUSEADDR: c_int = 0x0004;
const PORT_MAX_DELAY: u32 = u32::MAX;

#[repr(C)]
struct SockAddrIn {
    sin_len: u8,
    sin_family: u8,
    sin_port: u16,
    sin_addr: u32,
    sin_zero: [u8; 8],
}

extern "C" {
    fn xSemaphoreCreateMutex() -> *mut c_void;
    fn xSemaphoreTake(semaphore: *mut c_void, ticks_to_wait: u32) -> c_int;
    fn xSemaphoreGive(semaphore: *mut c_void) -> c_int;
    fn vSemaphoreDelete(semaphore: *mut c_void);

    fn xTaskCreate(
        task_code: extern "C" fn(*mut c_void),
        name: *const c_char,
        stack_depth: u32,
        parameters: *mut c_void,
        priority: c_uint,
        created_task: *mut *mut c_void,
    ) -> c_int;
    fn vTaskDelay(ticks_to_delay: u32);

    fn lwip_socket(domain: c_int, sock_type: c_int, protocol: c_int) -> c_int;
    fn lwip_connect(s: c_int, name: *const SockAddrIn, namelen: u32) -> c_int;
    fn lwip_bind(s: c_int, name: *const SockAddrIn, namelen: u32) -> c_int;
    fn lwip_listen(s: c_int, backlog: c_int) -> c_int;
    fn lwip_accept(s: c_int, addr: *mut SockAddrIn, addrlen: *mut u32) -> c_int;
    fn lwip_recv(s: c_int, mem: *mut c_void, len: usize, flags: c_int) -> isize;
    fn lwip_send(s: c_int, dataptr: *const c_void, size: usize, flags: c_int) -> isize;
    fn lwip_close(s: c_int) -> c_int;
    fn lwip_setsockopt(
        s: c_int,
        level: c_int,
        optname: c_int,
        optval: *const c_void,
        optlen: u32,
    ) -> c_int;
}

#[cfg(all(
    feature = "freertos-runtime",
    not(feature = "host"),
    not(test),
    not(feature = "esp32c6")
))]
mod runtime {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;
    use core::panic::PanicInfo;

    extern "C" {
        fn pvPortMalloc(wanted_size: usize) -> *mut c_void;
        fn vPortFree(pv: *mut c_void);
        fn abort() -> !;
    }

    struct FreeRtosAllocator;

    unsafe impl GlobalAlloc for FreeRtosAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let size = layout.size().max(1);
            pvPortMalloc(size).cast::<u8>()
        }

        unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
            if !ptr.is_null() {
                vPortFree(ptr.cast::<c_void>());
            }
        }
    }

    #[global_allocator]
    static GLOBAL_ALLOCATOR: FreeRtosAllocator = FreeRtosAllocator;

    #[panic_handler]
    fn panic(_info: &PanicInfo<'_>) -> ! {
        unsafe { abort() }
    }
}

/// Mutual exclusion lock backed by a FreeRTOS mutex semaphore.
pub struct FreeRtosMutex<T> {
    handle: AtomicPtr<c_void>,
    inner: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for FreeRtosMutex<T> {}
unsafe impl<T: Send> Sync for FreeRtosMutex<T> {}

impl<T> FreeRtosMutex<T> {
    /// Creates an unlocked `FreeRtosMutex` in `const` context.
    ///
    /// The underlying FreeRTOS semaphore is allocated lazily on first [`lock`](Self::lock).
    pub const fn new(value: T) -> Self {
        Self {
            handle: AtomicPtr::new(ptr::null_mut()),
            inner: UnsafeCell::new(value),
        }
    }

    /// Acquires the FreeRTOS mutex, blocking until available.
    pub fn lock(&self) -> FreeRtosMutexGuard<'_, T> {
        let mut sem = self.handle.load(Ordering::Acquire);
        if sem.is_null() {
            let created = unsafe { xSemaphoreCreateMutex() };
            match self.handle.compare_exchange(
                ptr::null_mut(),
                created,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => sem = created,
                Err(existing) => {
                    if !created.is_null() {
                        unsafe { vSemaphoreDelete(created) };
                    }
                    sem = existing;
                }
            }
        }

        if !sem.is_null() {
            unsafe {
                xSemaphoreTake(sem, PORT_MAX_DELAY);
            }
        }

        FreeRtosMutexGuard {
            mutex: self,
            handle: sem,
        }
    }
}

impl<T> Drop for FreeRtosMutex<T> {
    fn drop(&mut self) {
        let sem = *self.handle.get_mut();
        if !sem.is_null() {
            unsafe { vSemaphoreDelete(sem) };
        }
    }
}

/// RAII guard for [`FreeRtosMutex`].
pub struct FreeRtosMutexGuard<'a, T> {
    mutex: &'a FreeRtosMutex<T>,
    handle: *mut c_void,
}

impl<T> Deref for FreeRtosMutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { &*self.mutex.inner.get() }
    }
}

impl<T> DerefMut for FreeRtosMutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { &mut *self.mutex.inner.get() }
    }
}

impl<T> Drop for FreeRtosMutexGuard<'_, T> {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                xSemaphoreGive(self.handle);
            }
        }
    }
}

/// LwIP BSD-socket TCP stream implementing [`ByteStream`].
pub struct LwipStream {
    fd: c_int,
}

impl LwipStream {
    /// Wraps an existing open LwIP socket descriptor.
    pub fn from_raw_fd(fd: c_int) -> Self {
        Self { fd }
    }
}

impl ByteStream for LwipStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        if self.fd < 0 {
            return Err(TransportError::Closed);
        }
        let n = unsafe { lwip_recv(self.fd, buf.as_mut_ptr().cast::<c_void>(), buf.len(), 0) };
        if n < 0 {
            Err(TransportError::ReadFailed)
        } else {
            Ok(n as usize)
        }
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
        if self.fd < 0 {
            return Err(TransportError::Closed);
        }
        let mut offset = 0;
        while offset < data.len() {
            let n = unsafe {
                lwip_send(
                    self.fd,
                    data[offset..].as_ptr().cast::<c_void>(),
                    data.len() - offset,
                    0,
                )
            };
            if n <= 0 {
                return Err(TransportError::WriteFailed);
            }
            offset += n as usize;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), TransportError> {
        if self.fd >= 0 {
            let fd = self.fd;
            self.fd = -1;
            let rc = unsafe { lwip_close(fd) };
            if rc < 0 {
                return Err(TransportError::Other(rc));
            }
        }
        Ok(())
    }
}

impl Drop for LwipStream {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// LwIP TCP client connector for reaching LAN printers from FreeRTOS.
#[derive(Debug, Default, Clone, Copy)]
pub struct LwipConnector;

impl TcpConnector for LwipConnector {
    type Stream = LwipStream;

    fn connect(&mut self, host: &str, port: u16) -> Result<Self::Stream, TransportError> {
        let ipv4 = parse_ipv4(host).ok_or(TransportError::InvalidAddress)?;
        let fd = unsafe { lwip_socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) };
        if fd < 0 {
            return Err(TransportError::ConnectionFailed);
        }

        let addr = SockAddrIn {
            sin_len: core::mem::size_of::<SockAddrIn>() as u8,
            sin_family: AF_INET as u8,
            sin_port: port.to_be(),
            sin_addr: u32::from_be_bytes(ipv4).to_be(),
            sin_zero: [0; 8],
        };

        let rc = unsafe {
            lwip_connect(
                fd,
                &addr as *const SockAddrIn,
                core::mem::size_of::<SockAddrIn>() as u32,
            )
        };
        if rc < 0 {
            unsafe { lwip_close(fd) };
            return Err(TransportError::ConnectionFailed);
        }

        Ok(LwipStream::from_raw_fd(fd))
    }
}

fn parse_ipv4(host: &str) -> Option<[u8; 4]> {
    let mut octets = [0u8; 4];
    let mut count = 0usize;
    for part in host.trim().split('.') {
        if count >= 4 {
            return None;
        }
        octets[count] = part.parse::<u8>().ok()?;
        count += 1;
    }
    if count == 4 {
        Some(octets)
    } else {
        None
    }
}

static STATE_HUB: FreeRtosMutex<Option<ProxyStateHub>> = FreeRtosMutex::new(None);
static SERVER_STARTED: AtomicBool = AtomicBool::new(false);

fn with_hub<R>(f: impl FnOnce(&mut ProxyStateHub) -> R) -> R {
    let mut guard = STATE_HUB.lock();
    let hub = guard.get_or_insert_with(ProxyStateHub::new);
    f(hub)
}

/// Starts the FreeRTOS LwIP HTTP + WebSocket proxy task listening on `port`.
///
/// Returns `0` on success or a negative error code on failure.
#[no_mangle]
pub extern "C" fn gprint_freertos_start(port: u16) -> i32 {
    if SERVER_STARTED.swap(true, Ordering::AcqRel) {
        return 0;
    }

    with_hub(|_| {});

    let listen_fd = unsafe { lwip_socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) };
    if listen_fd < 0 {
        SERVER_STARTED.store(false, Ordering::Release);
        return -1;
    }

    let opt: c_int = 1;
    unsafe {
        lwip_setsockopt(
            listen_fd,
            SOL_SOCKET,
            SO_REUSEADDR,
            (&opt as *const c_int).cast::<c_void>(),
            core::mem::size_of::<c_int>() as u32,
        );
    }

    let addr = SockAddrIn {
        sin_len: core::mem::size_of::<SockAddrIn>() as u8,
        sin_family: AF_INET as u8,
        sin_port: port.to_be(),
        sin_addr: 0,
        sin_zero: [0; 8],
    };

    if unsafe {
        lwip_bind(
            listen_fd,
            &addr as *const SockAddrIn,
            core::mem::size_of::<SockAddrIn>() as u32,
        )
    } < 0
    {
        unsafe { lwip_close(listen_fd) };
        SERVER_STARTED.store(false, Ordering::Release);
        return -2;
    }

    if unsafe { lwip_listen(listen_fd, 4) } < 0 {
        unsafe { lwip_close(listen_fd) };
        SERVER_STARTED.store(false, Ordering::Release);
        return -3;
    }

    let param = Box::into_raw(Box::new(listen_fd)).cast::<c_void>();
    let task_name = b"gprint\0";
    let rc = unsafe {
        xTaskCreate(
            proxy_accept_task,
            task_name.as_ptr().cast::<c_char>(),
            8192,
            param,
            5,
            ptr::null_mut(),
        )
    };
    if rc <= 0 {
        unsafe {
            let _ = Box::from_raw(param.cast::<c_int>());
            lwip_close(listen_fd);
        }
        SERVER_STARTED.store(false, Ordering::Release);
        return -4;
    }

    0
}

/// Registers a printer with the global FreeRTOS proxy hub.
///
/// # Safety
///
/// All pointer arguments must be valid, non-null, NUL-terminated UTF-8 C strings.
#[no_mangle]
pub unsafe extern "C" fn gprint_register_printer(
    id: *const c_char,
    name: *const c_char,
    model: *const c_char,
    driver_id: *const c_char,
    host: *const c_char,
    port: u16,
) -> i32 {
    let Some(id) = cstr_to_string(id) else {
        return -1;
    };
    let Some(name) = cstr_to_string(name) else {
        return -1;
    };
    let Some(model) = cstr_to_string(model) else {
        return -1;
    };
    let Some(driver_id) = cstr_to_string(driver_id) else {
        return -1;
    };
    let Some(host) = cstr_to_string(host) else {
        return -1;
    };

    with_hub(|hub| {
        hub.register_printer(NewPrinterConfig {
            id,
            name,
            model,
            driver_id,
            host,
            port,
        });
    });
    0
}

unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok().map(ToString::to_string)
}

extern "C" fn proxy_accept_task(arg: *mut c_void) {
    let listen_fd = unsafe { *Box::from_raw(arg.cast::<c_int>()) };
    loop {
        let mut peer = SockAddrIn {
            sin_len: 0,
            sin_family: 0,
            sin_port: 0,
            sin_addr: 0,
            sin_zero: [0; 8],
        };
        let mut peer_len = core::mem::size_of::<SockAddrIn>() as u32;
        let client_fd = unsafe { lwip_accept(listen_fd, &mut peer, &mut peer_len) };
        if client_fd < 0 {
            unsafe { vTaskDelay(10) };
            continue;
        }

        let client_arg = Box::into_raw(Box::new(client_fd)).cast::<c_void>();
        let name = b"gprint_cli\0";
        let spawned = unsafe {
            xTaskCreate(
                client_task,
                name.as_ptr().cast::<c_char>(),
                8192,
                client_arg,
                4,
                ptr::null_mut(),
            )
        };
        if spawned <= 0 {
            unsafe {
                let _ = Box::from_raw(client_arg.cast::<c_int>());
                lwip_close(client_fd);
            }
        }
    }
}

extern "C" fn client_task(arg: *mut c_void) {
    let client_fd = unsafe { *Box::from_raw(arg.cast::<c_int>()) };
    let mut stream = LwipStream::from_raw_fd(client_fd);
    handle_freertos_connection(&mut stream);
}

fn handle_freertos_connection(stream: &mut LwipStream) {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 512];

    let req = loop {
        match HttpRequest::parse(&buf) {
            Ok(Some(req)) => break req,
            Ok(None) => {
                if buf.len() > 8192 {
                    return;
                }
                match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            }
            Err(_) => {
                let resp = build_http_response(
                    400,
                    "Bad Request",
                    "text/plain; charset=utf-8",
                    b"Invalid HTTP request",
                );
                let _ = stream.write_all(&resp);
                return;
            }
        }
    };

    let clean_path = req.path.split(['?', '#']).next().unwrap_or("/");
    if !req.is_websocket_upgrade || clean_path != "/ws" {
        if clean_path == "/health" {
            let resp = build_http_response(
                200,
                "OK",
                "application/json; charset=utf-8",
                b"{\"service\":\"gprint\",\"ws\":\"/ws\"}",
            );
            let _ = stream.write_all(&resp);
            return;
        }
        if let Some(asset) = crate::assets::lookup(clean_path) {
            let headers = build_http_headers(
                200,
                "OK",
                asset.content_type,
                asset.bytes.len(),
                asset.gzip.then_some("gzip"),
            );
            if stream.write_all(&headers).is_err() {
                return;
            }
            for chunk in asset.bytes.chunks(1460) {
                if stream.write_all(chunk).is_err() {
                    return;
                }
            }
            return;
        }
        let resp = build_http_response(404, "Not Found", "text/plain; charset=utf-8", b"Not Found");
        let _ = stream.write_all(&resp);
        return;
    }

    let Some(key) = req.sec_websocket_key.as_deref() else {
        return;
    };
    let handshake = build_ws_handshake_response(key);
    if stream.write_all(&handshake).is_err() {
        return;
    }

    let snapshot = with_hub(|hub| hub.snapshot());
    if send_ws_json(
        stream,
        &ServerMessage::PrintersSnapshot { printers: snapshot },
    )
    .is_err()
    {
        return;
    }

    let mut ws_buf = buf[req.header_end..].to_vec();
    let mut channels: Vec<(u16, String, ChannelPurpose, LwipStream, u64, u64)> = Vec::new();
    let mut connector = LwipConnector;

    loop {
        loop {
            let (frame, consumed) = match decode_frame_limited(&ws_buf, MAX_CLIENT_PAYLOAD) {
                Ok(Some(decoded)) => decoded,
                Ok(None) => break,
                Err(err) => {
                    let close =
                        encode_frame(WsOpcode::Close, &err.close_code().to_be_bytes(), None);
                    let _ = stream.write_all(&close);
                    return;
                }
            };
            ws_buf.drain(..consumed);
            match frame.opcode {
                WsOpcode::Close => {
                    let close_frame = encode_frame(WsOpcode::Close, &[], None);
                    let _ = stream.write_all(&close_frame);
                    return;
                }
                WsOpcode::Ping => {
                    let pong = encode_frame(WsOpcode::Pong, &frame.payload, None);
                    if stream.write_all(&pong).is_err() {
                        return;
                    }
                }
                WsOpcode::Text => {
                    if let Ok(text) = core::str::from_utf8(&frame.payload) {
                        if let Ok(msg) = serde_json::from_str::<ClientMessage>(text) {
                            handle_freertos_client_msg(stream, &mut connector, &mut channels, msg);
                        }
                    }
                }
                WsOpcode::Binary => {
                    if let Some((cid, payload)) = decode_channel_frame(&frame.payload) {
                        if let Some((_, pid, purpose, pstream, sent, total)) =
                            channels.iter_mut().find(|c| c.0 == cid)
                        {
                            if pstream.write_all(payload).is_err() {
                                let entry = with_hub(|hub| {
                                    hub.set_error(pid, "printer stream write failed").ok()
                                });
                                if let Some(printer) = entry {
                                    let _ = send_ws_json(
                                        stream,
                                        &ServerMessage::PrinterStatus { printer },
                                    );
                                }
                                let _ = send_ws_json(
                                    stream,
                                    &ServerMessage::ChannelError {
                                        channel_id: cid,
                                        message: "printer stream write failed".to_string(),
                                    },
                                );
                            } else if *purpose == ChannelPurpose::Upload {
                                *sent += payload.len() as u64;
                                if let Some(printer) =
                                    with_hub(|hub| hub.record_upload_progress(pid, *sent, *total))
                                {
                                    let _ = send_ws_json(
                                        stream,
                                        &ServerMessage::PrinterStatus { printer },
                                    );
                                }
                            }
                            let mut rx = [0u8; 512];
                            if let Ok(n) = pstream.read(&mut rx) {
                                if n > 0 {
                                    let reply = encode_channel_frame(cid, &rx[..n]);
                                    let frame = encode_frame(WsOpcode::Binary, &reply, None);
                                    let _ = stream.write_all(&frame);
                                }
                            }
                        }
                    }
                }
                WsOpcode::Continuation | WsOpcode::Pong => {}
            }
        }

        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => ws_buf.extend_from_slice(&tmp[..n]),
        }
    }
}

fn handle_freertos_client_msg(
    stream: &mut LwipStream,
    connector: &mut LwipConnector,
    channels: &mut Vec<(u16, String, ChannelPurpose, LwipStream, u64, u64)>,
    msg: ClientMessage,
) {
    match msg {
        ClientMessage::ListPrinters => {
            let printers = with_hub(|hub| hub.snapshot());
            let _ = send_ws_json(stream, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::RegisterPrinter { printer } => {
            let printers = with_hub(|hub| {
                hub.register_printer(printer);
                hub.snapshot()
            });
            let _ = send_ws_json(stream, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::RemovePrinter { printer_id } => {
            let printers = with_hub(|hub| {
                hub.remove_printer(&printer_id);
                hub.snapshot()
            });
            let _ = send_ws_json(stream, &ServerMessage::PrintersSnapshot { printers });
        }
        ClientMessage::OpenChannel {
            channel_id,
            printer_id,
            purpose,
            filename,
            total_bytes,
        } => {
            let target: Option<PrinterEntry> = with_hub(|hub| hub.get_printer(&printer_id));
            let Some(printer) = target else {
                let _ = send_ws_json(
                    stream,
                    &ServerMessage::ChannelError {
                        channel_id,
                        message: format!("unknown printer '{printer_id}'"),
                    },
                );
                return;
            };

            if purpose == ChannelPurpose::Upload {
                let res = with_hub(|hub| hub.begin_upload(&printer_id, &filename, total_bytes));
                if let Err(message) = res {
                    let _ = send_ws_json(
                        stream,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message,
                        },
                    );
                    return;
                }
            }

            match connector.connect(&printer.host, printer.port) {
                Ok(pstream) => {
                    channels.push((
                        channel_id,
                        printer_id.clone(),
                        purpose,
                        pstream,
                        0,
                        total_bytes,
                    ));
                    if purpose == ChannelPurpose::Upload {
                        if let Some(updated) = with_hub(|hub| hub.get_printer(&printer_id)) {
                            let _ = send_ws_json(
                                stream,
                                &ServerMessage::PrinterStatus { printer: updated },
                            );
                        }
                    }
                    let _ = send_ws_json(
                        stream,
                        &ServerMessage::ChannelOpened {
                            channel_id,
                            printer_id,
                        },
                    );
                }
                Err(err) => {
                    let err_msg = format!("connection failed: {err}");
                    if let Ok(updated) = with_hub(|hub| hub.set_error(&printer_id, &err_msg)) {
                        let _ = send_ws_json(
                            stream,
                            &ServerMessage::PrinterStatus { printer: updated },
                        );
                    }
                    let _ = send_ws_json(
                        stream,
                        &ServerMessage::ChannelError {
                            channel_id,
                            message: err_msg,
                        },
                    );
                }
            }
        }
        ClientMessage::CloseChannel { channel_id } => {
            if let Some(pos) = channels.iter().position(|c| c.0 == channel_id) {
                let (_, pid, purpose, mut pstream, _, _) = channels.remove(pos);
                let _ = pstream.close();
                if purpose == ChannelPurpose::Upload {
                    if let Some(updated) = with_hub(|hub| hub.finish_upload(&pid)) {
                        let _ = send_ws_json(
                            stream,
                            &ServerMessage::PrinterStatus { printer: updated },
                        );
                    }
                }
            }
            let _ = send_ws_json(
                stream,
                &ServerMessage::ChannelClosed {
                    channel_id,
                    reason: "closed by client".to_string(),
                },
            );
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
            let res = with_hub(|hub| {
                hub.apply_status_report_with_t1(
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
                Ok(printer) => {
                    let _ = send_ws_json(stream, &ServerMessage::PrinterStatus { printer });
                }
                Err(message) => {
                    let _ = send_ws_json(stream, &ServerMessage::Error { message });
                }
            }
        }
        ClientMessage::ClearBed { printer_id } => {
            match with_hub(|hub| hub.clear_bed(&printer_id)) {
                Ok(printer) => {
                    let _ = send_ws_json(stream, &ServerMessage::PrinterStatus { printer });
                }
                Err(message) => {
                    let _ = send_ws_json(stream, &ServerMessage::Error { message });
                }
            }
        }
        ClientMessage::ClearError { printer_id } => {
            match with_hub(|hub| hub.clear_error(&printer_id)) {
                Ok(printer) => {
                    let _ = send_ws_json(stream, &ServerMessage::PrinterStatus { printer });
                }
                Err(message) => {
                    let _ = send_ws_json(stream, &ServerMessage::Error { message });
                }
            }
        }
    }
}

fn send_ws_json(stream: &mut LwipStream, msg: &ServerMessage) -> Result<(), TransportError> {
    let json = serde_json::to_vec(msg).map_err(|_| TransportError::WriteFailed)?;
    let frame = encode_frame(WsOpcode::Text, &json, None);
    stream.write_all(&frame)
}
