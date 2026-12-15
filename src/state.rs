//! Shared `#![no_std]` multi-client printer state hub and WebSocket JSON wire protocol.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Live lifecycle phase for a managed printer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrinterPhase {
    Ready,
    Uploading {
        percent: u8,
        bytes_sent: u64,
        total_bytes: u64,
        filename: String,
    },
    Printing {
        percent: u8,
        progress_bytes: u64,
        total_bytes: u64,
        filename: String,
    },
    DoneNeedsClear {
        filename: String,
    },
    Error {
        message: String,
    },
}

/// Full printer descriptor and live status snapshot shared across all clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterEntry {
    pub id: String,
    pub name: String,
    pub model: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    pub phase: PrinterPhase,
    pub nozzle_temp: i32,
    pub nozzle_target: i32,
    #[serde(default)]
    pub nozzle_temp_t1: i32,
    #[serde(default)]
    pub nozzle_target_t1: i32,
    pub bed_temp: i32,
    pub bed_target: i32,
    pub active_file: String,
}

/// Configuration payload for registering a printer with the proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPrinterConfig {
    pub id: String,
    pub name: String,
    pub model: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
}

/// Intended purpose of a binary data channel opened to a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelPurpose {
    Control,
    Upload,
}

/// JSON control messages sent by browser clients over `/ws`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    ListPrinters,
    RegisterPrinter {
        printer: NewPrinterConfig,
    },
    RemovePrinter {
        printer_id: String,
    },
    OpenChannel {
        channel_id: u16,
        printer_id: String,
        purpose: ChannelPurpose,
        #[serde(default)]
        filename: String,
        #[serde(default)]
        total_bytes: u64,
    },
    CloseChannel {
        channel_id: u16,
    },
    ReportStatus {
        printer_id: String,
        #[serde(default)]
        machine_status: String,
        #[serde(default)]
        current_file: String,
        #[serde(default)]
        nozzle_temp: i32,
        #[serde(default)]
        nozzle_target: i32,
        #[serde(default)]
        nozzle_temp_t1: i32,
        #[serde(default)]
        nozzle_target_t1: i32,
        #[serde(default)]
        bed_temp: i32,
        #[serde(default)]
        bed_target: i32,
        #[serde(default)]
        progress_bytes: u64,
        #[serde(default)]
        total_bytes: u64,
        #[serde(default)]
        done_needs_clear: bool,
        #[serde(default)]
        error: Option<String>,
    },
    ClearBed {
        printer_id: String,
    },
    ClearError {
        printer_id: String,
    },
}

/// JSON control messages broadcast or sent by the proxy to WebSocket clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    PrintersSnapshot { printers: Vec<PrinterEntry> },
    PrinterStatus { printer: PrinterEntry },
    ChannelOpened { channel_id: u16, printer_id: String },
    ChannelClosed { channel_id: u16, reason: String },
    ChannelError { channel_id: u16, message: String },
    Error { message: String },
}

/// Encodes a multiplexed binary data channel frame as `[channel_id: u16 BE][payload]`.
///
/// # Examples
///
/// ```
/// use gprint::state::{decode_channel_frame, encode_channel_frame};
///
/// let frame = encode_channel_frame(7, b"~M601 S1\r\n");
/// assert_eq!(&frame[..2], &[0x00, 0x07]);
/// let (cid, payload) = decode_channel_frame(&frame).unwrap();
/// assert_eq!(cid, 7);
/// assert_eq!(payload, b"~M601 S1\r\n");
/// ```
pub fn encode_channel_frame(channel_id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.extend_from_slice(&channel_id.to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// Decodes `[channel_id: u16 BE][payload]` from a binary WebSocket frame payload.
///
/// Returns `None` if fewer than 2 bytes are present.
pub fn decode_channel_frame(data: &[u8]) -> Option<(u16, &[u8])> {
    if data.len() < 2 {
        return None;
    }
    let channel_id = u16::from_be_bytes([data[0], data[1]]);
    Some((channel_id, &data[2..]))
}

/// Centralized multi-client printer state hub.
///
/// Tracks each configured printer across `Ready`, `Uploading`, `Printing`,
/// `DoneNeedsClear`, and `Error`. Notably, `DoneNeedsClear` persists across
/// subsequent idle firmware polls until a user explicitly clears the bed.
///
/// # Examples
///
/// ```
/// use gprint::state::{NewPrinterConfig, PrinterPhase, ProxyStateHub};
///
/// let mut hub = ProxyStateHub::new();
/// hub.register_printer(NewPrinterConfig {
///     id: "ff1".into(),
///     name: "Adventurer 3".into(),
///     model: "Adventurer 3 Lite".into(),
///     driver_id: "flashforge".into(),
///     host: "192.168.1.50".into(),
///     port: 8899,
/// });
///
/// hub.begin_upload("ff1", "benchy.gx", 1000).unwrap();
/// let entry = hub.record_upload_progress("ff1", 500, 1000).unwrap();
/// assert!(matches!(entry.phase, PrinterPhase::Uploading { percent: 50, .. }));
///
/// // Printer starts building from SD.
/// let printing = hub
///     .apply_status_report("ff1", "BUILDING_FROM_SD", "benchy.gx", 210, 210, 50, 50, 250, 1000, false, None)
///     .unwrap();
/// assert!(matches!(printing.phase, PrinterPhase::Printing { percent: 25, .. }));
///
/// // Firmware reports READY after print finishes -> DoneNeedsClear.
/// let done = hub
///     .apply_status_report("ff1", "READY", "benchy.gx", 25, 0, 25, 0, 1000, 1000, false, None)
///     .unwrap();
/// assert!(matches!(done.phase, PrinterPhase::DoneNeedsClear { .. }));
///
/// // Another idle READY poll must preserve DoneNeedsClear.
/// let still_done = hub
///     .apply_status_report("ff1", "READY", "", 24, 0, 24, 0, 0, 0, false, None)
///     .unwrap();
/// assert!(matches!(still_done.phase, PrinterPhase::DoneNeedsClear { .. }));
///
/// // User clears the bed -> Ready.
/// let ready = hub.clear_bed("ff1").unwrap();
/// assert_eq!(ready.phase, PrinterPhase::Ready);
/// ```
#[derive(Debug, Clone, Default)]
pub struct ProxyStateHub {
    printers: Vec<PrinterEntry>,
}

impl ProxyStateHub {
    /// Creates an empty printer state hub.
    pub const fn new() -> Self {
        Self {
            printers: Vec::new(),
        }
    }

    /// Creates a hub pre-populated with initial printer entries.
    pub fn with_printers(printers: Vec<PrinterEntry>) -> Self {
        Self { printers }
    }

    /// Returns a cloned snapshot of all registered printers.
    pub fn snapshot(&self) -> Vec<PrinterEntry> {
        self.printers.clone()
    }

    /// Looks up a printer by its ID.
    pub fn get_printer(&self, id: &str) -> Option<PrinterEntry> {
        self.printers.iter().find(|p| p.id == id).cloned()
    }

    /// Registers a new printer or updates connection metadata for an existing ID.
    pub fn register_printer(&mut self, config: NewPrinterConfig) -> PrinterEntry {
        if let Some(existing) = self.printers.iter_mut().find(|p| {
            p.id == config.id
                || (!config.host.is_empty() && p.host == config.host && p.port == config.port)
        }) {
            existing.name = config.name;
            existing.model = config.model;
            existing.driver_id = config.driver_id;
            existing.host = config.host;
            existing.port = config.port;
            return existing.clone();
        }

        let entry = PrinterEntry {
            id: config.id,
            name: config.name,
            model: config.model,
            driver_id: config.driver_id,
            host: config.host,
            port: config.port,
            phase: PrinterPhase::Ready,
            nozzle_temp: 0,
            nozzle_target: 0,
            nozzle_temp_t1: 0,
            nozzle_target_t1: 0,
            bed_temp: 0,
            bed_target: 0,
            active_file: String::new(),
        };
        self.printers.push(entry.clone());
        entry
    }

    /// Removes a printer by ID, returning `true` if it existed.
    pub fn remove_printer(&mut self, id: &str) -> bool {
        let Some(pos) = self.printers.iter().position(|p| p.id == id) else {
            return false;
        };
        self.printers.remove(pos);
        true
    }

    /// Transitions a `Ready` printer to `Uploading`. Rejects busy or un-cleared printers.
    pub fn begin_upload(
        &mut self,
        printer_id: &str,
        filename: &str,
        total_bytes: u64,
    ) -> Result<PrinterEntry, String> {
        let entry = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer_id)
            .ok_or_else(|| format!("unknown printer '{printer_id}'"))?;

        match &entry.phase {
            PrinterPhase::Ready => {
                entry.active_file = filename.to_string();
                entry.phase = PrinterPhase::Uploading {
                    percent: 0,
                    bytes_sent: 0,
                    total_bytes,
                    filename: filename.to_string(),
                };
                Ok(entry.clone())
            }
            PrinterPhase::Uploading { .. } => {
                Err(format!("printer '{printer_id}' is already uploading"))
            }
            PrinterPhase::Printing { .. } => {
                Err(format!("printer '{printer_id}' is currently printing"))
            }
            PrinterPhase::DoneNeedsClear { .. } => Err(format!(
                "printer '{printer_id}' bed needs clearing before uploading"
            )),
            PrinterPhase::Error { message } => Err(format!(
                "printer '{printer_id}' is in error state: {message}"
            )),
        }
    }

    /// Updates byte progress for a printer currently in `Uploading`.
    pub fn record_upload_progress(
        &mut self,
        printer_id: &str,
        bytes_sent: u64,
        total_bytes: u64,
    ) -> Option<PrinterEntry> {
        let entry = self.printers.iter_mut().find(|p| p.id == printer_id)?;
        if let PrinterPhase::Uploading {
            percent,
            bytes_sent: cur_sent,
            total_bytes: cur_total,
            ..
        } = &mut entry.phase
        {
            if total_bytes > 0 {
                *cur_total = total_bytes;
            }
            *cur_sent = bytes_sent;
            *percent = compute_percent(bytes_sent, *cur_total);
            return Some(entry.clone());
        }
        None
    }

    /// Completes an upload channel if the printer is still in `Uploading`.
    ///
    /// Transitions `Uploading` back to `Ready` (so upload-only jobs return to idle
    /// and print-starting jobs can transition on `ReportStatus`). Leaves `Printing`,
    /// `DoneNeedsClear`, and `Error` untouched.
    pub fn finish_upload(&mut self, printer_id: &str) -> Option<PrinterEntry> {
        let entry = self.printers.iter_mut().find(|p| p.id == printer_id)?;
        if matches!(entry.phase, PrinterPhase::Uploading { .. }) {
            entry.phase = PrinterPhase::Ready;
            return Some(entry.clone());
        }
        None
    }

    /// Applies a firmware status report from a connected client poll.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_status_report(
        &mut self,
        printer_id: &str,
        machine_status: &str,
        current_file: &str,
        nozzle_temp: i32,
        nozzle_target: i32,
        bed_temp: i32,
        bed_target: i32,
        progress_bytes: u64,
        total_bytes: u64,
        done_needs_clear: bool,
        error: Option<&str>,
    ) -> Result<PrinterEntry, String> {
        self.apply_status_report_with_t1(
            printer_id,
            machine_status,
            current_file,
            nozzle_temp,
            nozzle_target,
            0,
            0,
            bed_temp,
            bed_target,
            progress_bytes,
            total_bytes,
            done_needs_clear,
            error,
        )
    }

    /// Applies a firmware status report including optional secondary extruder (`T1`) temperatures.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_status_report_with_t1(
        &mut self,
        printer_id: &str,
        machine_status: &str,
        current_file: &str,
        nozzle_temp: i32,
        nozzle_target: i32,
        nozzle_temp_t1: i32,
        nozzle_target_t1: i32,
        bed_temp: i32,
        bed_target: i32,
        progress_bytes: u64,
        total_bytes: u64,
        done_needs_clear: bool,
        error: Option<&str>,
    ) -> Result<PrinterEntry, String> {
        let entry = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer_id)
            .ok_or_else(|| format!("unknown printer '{printer_id}'"))?;

        entry.nozzle_temp = nozzle_temp;
        entry.nozzle_target = nozzle_target;
        entry.nozzle_temp_t1 = nozzle_temp_t1;
        entry.nozzle_target_t1 = nozzle_target_t1;
        entry.bed_temp = bed_temp;
        entry.bed_target = bed_target;

        if !current_file.is_empty() {
            entry.active_file = current_file.to_string();
        }

        let effective_file = if !current_file.is_empty() {
            current_file.to_string()
        } else if !entry.active_file.is_empty() {
            entry.active_file.clone()
        } else {
            match &entry.phase {
                PrinterPhase::Printing { filename, .. }
                | PrinterPhase::Uploading { filename, .. }
                | PrinterPhase::DoneNeedsClear { filename } => filename.clone(),
                _ => String::new(),
            }
        };

        if let Some(msg) = error.map(str::trim).filter(|m| !m.is_empty()) {
            entry.phase = PrinterPhase::Error {
                message: msg.to_string(),
            };
            return Ok(entry.clone());
        }

        if done_needs_clear {
            entry.phase = PrinterPhase::DoneNeedsClear {
                filename: effective_file,
            };
            return Ok(entry.clone());
        }

        let status = machine_status.trim();
        if is_printing_status(status) {
            let percent = compute_percent(progress_bytes, total_bytes);
            entry.phase = PrinterPhase::Printing {
                percent,
                progress_bytes,
                total_bytes,
                filename: effective_file,
            };
            return Ok(entry.clone());
        }

        if is_idle_or_completed_status(status) {
            match &entry.phase {
                PrinterPhase::Printing { .. } => {
                    entry.phase = PrinterPhase::DoneNeedsClear {
                        filename: effective_file,
                    };
                }
                PrinterPhase::DoneNeedsClear { .. } | PrinterPhase::Uploading { .. } => {}
                _ => {
                    entry.phase = PrinterPhase::Ready;
                }
            }
            return Ok(entry.clone());
        }

        // Unrecognized or empty machine_status: preserve active Uploading/Printing/DoneNeedsClear.
        match &entry.phase {
            PrinterPhase::Uploading { .. }
            | PrinterPhase::Printing { .. }
            | PrinterPhase::DoneNeedsClear { .. } => {}
            _ => {
                entry.phase = PrinterPhase::Ready;
            }
        }
        Ok(entry.clone())
    }

    /// Clears `DoneNeedsClear` back to `Ready` once the user removes the print from the bed.
    pub fn clear_bed(&mut self, printer_id: &str) -> Result<PrinterEntry, String> {
        let entry = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer_id)
            .ok_or_else(|| format!("unknown printer '{printer_id}'"))?;

        match &entry.phase {
            PrinterPhase::DoneNeedsClear { .. } | PrinterPhase::Ready => {
                entry.phase = PrinterPhase::Ready;
                entry.active_file.clear();
                Ok(entry.clone())
            }
            PrinterPhase::Uploading { .. } => Err(format!(
                "cannot clear bed while '{printer_id}' is uploading"
            )),
            PrinterPhase::Printing { .. } => {
                Err(format!("cannot clear bed while '{printer_id}' is printing"))
            }
            PrinterPhase::Error { message } => Err(format!(
                "printer '{printer_id}' has active error: {message}"
            )),
        }
    }

    /// Transitions a printer to `Error { message }`.
    pub fn set_error(&mut self, printer_id: &str, message: &str) -> Result<PrinterEntry, String> {
        let entry = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer_id)
            .ok_or_else(|| format!("unknown printer '{printer_id}'"))?;
        entry.phase = PrinterPhase::Error {
            message: message.to_string(),
        };
        Ok(entry.clone())
    }

    /// Resets `Error` back to `Ready`.
    pub fn clear_error(&mut self, printer_id: &str) -> Result<PrinterEntry, String> {
        let entry = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer_id)
            .ok_or_else(|| format!("unknown printer '{printer_id}'"))?;

        match &entry.phase {
            PrinterPhase::Error { .. } | PrinterPhase::Ready => {
                entry.phase = PrinterPhase::Ready;
                Ok(entry.clone())
            }
            PrinterPhase::Uploading { .. } | PrinterPhase::Printing { .. } => {
                Err(format!("printer '{printer_id}' is busy"))
            }
            PrinterPhase::DoneNeedsClear { .. } => {
                Err(format!("printer '{printer_id}' bed needs clearing"))
            }
        }
    }
}

fn compute_percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let pct = done.saturating_mul(100) / total;
    if pct > 100 {
        100
    } else {
        pct as u8
    }
}

fn is_printing_status(status: &str) -> bool {
    status.eq_ignore_ascii_case("building_from_sd") || status.eq_ignore_ascii_case("printing")
}

fn is_idle_or_completed_status(status: &str) -> bool {
    status.eq_ignore_ascii_case("ready")
        || status.eq_ignore_ascii_case("idle")
        || status.eq_ignore_ascii_case("completed")
}
