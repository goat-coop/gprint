//! CLI entry point for running the host `gprint` server.

use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use gprint::host_server::ProxyServer;
use gprint::state::{PrinterEntry, PrinterPhase};

fn main() {
    let mut bind = String::from("0.0.0.0:8080");
    let mut web_dir_override: Option<PathBuf> = None;
    let mut wasm_path_override: Option<PathBuf> = None;
    let mut printers = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => {
                if let Some(v) = args.next() {
                    bind = v;
                }
            }
            "--web" => {
                if let Some(v) = args.next() {
                    web_dir_override = Some(PathBuf::from(v));
                }
            }
            "--wasm" => {
                if let Some(v) = args.next() {
                    wasm_path_override = Some(PathBuf::from(v));
                }
            }
            "--printer" => {
                if let Some(spec) = args.next() {
                    if let Some(entry) = parse_printer_spec(&spec) {
                        printers.push(entry);
                    } else {
                        eprintln!("invalid --printer spec (expected id:name:model:driver_id:host:port): {spec}");
                        std::process::exit(2);
                    }
                }
            }
            "--help" | "-h" => {
                println!(
                    "Usage: gprint [--bind ADDR] [--web DIR] [--wasm FILE] [--printer ID:NAME:MODEL:DRIVER:HOST:PORT]"
                );
                return;
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let web_dir = web_dir_override.unwrap_or_else(|| PathBuf::from("web"));
    let wasm_path = wasm_path_override.unwrap_or_else(|| web_dir.join("gslicer.wasm"));

    let handle = ProxyServer::start(&bind, web_dir.clone(), wasm_path.clone(), printers)
        .unwrap_or_else(|e| {
            eprintln!("failed to start gprint on {bind}: {e}");
            std::process::exit(1);
        });
    println!(
        "gprint listening on http://{} (web: {}, wasm: {})",
        handle.addr(),
        web_dir.display(),
        wasm_path.display()
    );

    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

fn parse_printer_spec(spec: &str) -> Option<PrinterEntry> {
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let port = parts[5].parse::<u16>().ok()?;
    Some(PrinterEntry {
        id: parts[0].to_string(),
        name: parts[1].to_string(),
        model: parts[2].to_string(),
        driver_id: parts[3].to_string(),
        host: parts[4].to_string(),
        port,
        phase: PrinterPhase::Ready,
        nozzle_temp: 0,
        nozzle_target: 0,
        nozzle_temp_t1: 0,
        nozzle_target_t1: 0,
        bed_temp: 0,
        bed_target: 0,
        active_file: String::new(),
    })
}
