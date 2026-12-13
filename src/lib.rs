//! Standalone `#![no_std]` HTTP + WebSocket bridge between browsers and 3D printers.
//!
//! Provides a pure-Rust RFC 6455 WebSocket codec, HTTP/1.1 parser, shared
//! multi-client printer state hub, and sans-I/O transport traits suitable for
//! ESP32-C6 / FreeRTOS (`riscv32imac-unknown-none-elf`) as well as a `host`
//! server mode for development and testing.

#![cfg_attr(not(any(feature = "host", test)), no_std)]

extern crate alloc;

pub mod assets;
pub mod dhcp;
pub mod http;
pub mod mdns;
pub mod state;
pub mod transport;
pub mod tunnel;
pub mod ws;

#[cfg(feature = "freertos")]
pub mod freertos;

#[cfg(feature = "esp32c6")]
pub mod esp32c6;

#[cfg(feature = "host")]
pub mod host_server;
