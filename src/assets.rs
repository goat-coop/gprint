//! Flash-embedded static web UI and WASM binary assets for `#![no_std]` ESP32-C6 serving.

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

/// Static web asset stored in flash (typically gzip-compressed at compile time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedAsset {
    pub bytes: &'static [u8],
    pub content_type: &'static str,
    pub gzip: bool,
}

/// Returns `true` when `gslicer.wasm` was found and embedded at build time.
pub fn has_wasm() -> bool {
    HAS_EMBEDDED_WASM && !EMBEDDED_WASM.is_empty()
}

/// Looks up an embedded static web asset by request path (ignoring query strings).
///
/// # Examples
///
/// ```
/// use gprint::assets::lookup;
///
/// let index = lookup("/").expect("index.html is embedded");
/// assert_eq!(index.content_type, "text/html; charset=utf-8");
/// assert!(!index.bytes.is_empty());
///
/// if let Some(boot) = lookup("/boot.js?v=1") {
///     assert_eq!(boot.content_type, "application/javascript; charset=utf-8");
/// }
///
/// if let Some(logo) = lookup("/assets/goat.svg") {
///     assert_eq!(logo.content_type, "image/svg+xml");
///     assert!(!logo.bytes.is_empty());
/// }
///
/// assert!(lookup("/nonexistent").is_none());
/// ```
pub fn lookup(path: &str) -> Option<EmbeddedAsset> {
    lookup_with_wasm(path, has_wasm())
}

pub(crate) fn lookup_with_wasm(path: &str, wasm_available: bool) -> Option<EmbeddedAsset> {
    let clean = path.split(['?', '#']).next().unwrap_or("/");
    match clean {
        "/" | "/index.html" if !REMOTE_ASSETS && !wasm_available => Some(EmbeddedAsset {
            bytes: include_bytes!("../assets/index.html"),
            content_type: "text/html; charset=utf-8",
            gzip: false,
        }),
        "/" | "/index.html" => Some(EmbeddedAsset {
            bytes: EMBEDDED_INDEX,
            content_type: "text/html; charset=utf-8",
            gzip: EMBEDDED_INDEX_GZIP,
        }),
        "/style.css" if !EMBEDDED_STYLE.is_empty() => Some(EmbeddedAsset {
            bytes: EMBEDDED_STYLE,
            content_type: "text/css; charset=utf-8",
            gzip: EMBEDDED_STYLE_GZIP,
        }),
        "/boot.js" if !EMBEDDED_BOOT.is_empty() => Some(EmbeddedAsset {
            bytes: EMBEDDED_BOOT,
            content_type: "application/javascript; charset=utf-8",
            gzip: EMBEDDED_BOOT_GZIP,
        }),
        "/assets/goat.svg" | "/goat.svg" if !EMBEDDED_GOAT_SVG.is_empty() => Some(EmbeddedAsset {
            bytes: EMBEDDED_GOAT_SVG,
            content_type: "image/svg+xml",
            gzip: EMBEDDED_GOAT_SVG_GZIP,
        }),
        "/gslicer.wasm" if has_wasm() => Some(EmbeddedAsset {
            bytes: EMBEDDED_WASM,
            content_type: "application/wasm",
            gzip: EMBEDDED_WASM_GZIP,
        }),
        _ => None,
    }
}
