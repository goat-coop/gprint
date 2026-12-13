//! ESP32-C6 hardware support constants, heap initialization, and IDF metadata.

pub use esp_hal;

/// Recommended internal SRAM heap reservation for Wi-Fi, TLS, WebSocket frames, and printer state.
pub const RECOMMENDED_HEAP_BYTES: usize = 160 * 1024;

/// Maximum concurrent browser WebSocket clients targeted for ESP32-C6 STA interface.
pub const MAX_WS_CLIENTS: usize = 4;

/// Maximum concurrent browser WebSocket clients targeted for ESP32-C6 SoftAP interface.
pub const MAX_AP_WS_CLIENTS: usize = 2;

/// Streaming buffer size in bytes for forwarding printer TCP chunks without buffering jobs.
pub const CHANNEL_BUF_SIZE: usize = 4096;

esp_bootloader_esp_idf::esp_app_desc!();

/// Initializes the global `esp-alloc` heap allocator with [`RECOMMENDED_HEAP_BYTES`].
///
/// Must be called once during early firmware startup before any `alloc` operations.
pub fn init_heap() {
    esp_alloc::heap_allocator!(size: RECOMMENDED_HEAP_BYTES);
}
