use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let web_dir = manifest_dir.join("assets/gslicer");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    let index_src = web_dir.join("index.html");
    let style_src = web_dir.join("style.css");
    let boot_src = web_dir.join("boot.js");
    let goat_svg_src = manifest_dir.join("assets/goat.svg");
    let web_wasm_src = web_dir.join("gslicer.wasm");
    for path in [&web_dir, &goat_svg_src] {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    for var in [
        "WIFI_SSID",
        "WIFI_PASS",
        "MDNS_HOST",
        "AP_SSID",
        "AP_PASS",
        "AP_CHANNEL",
        "XIAO_ANTENNA",
        "ASSET_BASE_URL",
        "PRINTER_HOST",
        "PRINTER_PORT",
        "PRINTER_NAME",
        "PRINTER_DRIVER",
        "TUNNEL_URL",
        "GPRINT_UNIT_CODE",
        "GPRINT_UNIT_SECRET",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let is_esp32c6 = env::var_os("CARGO_FEATURE_ESP32C6").is_some();
    if target_arch == "riscv32" && is_esp32c6 {
        println!("cargo:rustc-link-arg-bins=-Tlinkall.x");
    }

    let asset_base = match env::var("ASSET_BASE_URL") {
        Ok(val) => val.trim().trim_end_matches('/').to_string(),
        Err(_) => String::new(),
    };
    let thin_proxy_html = !asset_base.is_empty();

    // In remote-asset mode (`ASSET_BASE_URL` set), serve a tiny bootstrap page
    // that fetches `index.html` and modules from the remote GSlicer host over
    // CORS. Fetching `index.html` dynamically avoids firmware-to-UI drift when
    // GSlicer adds tabs or controls, and keeps `window.location` on HTTP so
    // same-origin `ws://<bridge>/ws` avoids HTTPS mixed-content blocks.
    let proxy_index = if thin_proxy_html {
        build_remote_bootstrap_html(&asset_base)
    } else {
        let raw_index = fs::read_to_string(&index_src).expect("read bundled GSlicer index");
        raw_index.replace(
            "<script type=\"module\" src=\"/boot.js\"></script>",
            "<script>window.GSLICER_CONFIG={proxy:true};</script>\n    <script type=\"module\" src=\"/boot.js\"></script>",
        )
    };
    let generated_index = out_dir.join("proxy_index.html");
    fs::write(&generated_index, proxy_index).expect("write proxy_index.html");

    let (index_file, index_gz) = pack_asset(Some(&generated_index), "index.html", &out_dir);
    let (style_file, style_gz) = if thin_proxy_html {
        pack_asset(None, "style.css", &out_dir)
    } else {
        pack_asset(Some(&style_src), "style.css", &out_dir)
    };
    let (boot_file, boot_gz) = if thin_proxy_html {
        pack_asset(None, "boot.js", &out_dir)
    } else {
        pack_asset(Some(&boot_src), "boot.js", &out_dir)
    };
    let (goat_svg_file, goat_svg_gz) = if thin_proxy_html {
        pack_asset(None, "goat.svg", &out_dir)
    } else {
        pack_asset(Some(&goat_svg_src), "goat.svg", &out_dir)
    };

    let wasm_src = if thin_proxy_html {
        None
    } else if web_wasm_src.is_file() {
        Some(web_wasm_src)
    } else {
        None
    };
    let has_wasm = wasm_src.is_some();
    let (wasm_file, wasm_gz) = pack_asset(wasm_src.as_deref(), "gslicer.wasm", &out_dir);

    let generated = format!(
        "pub const EMBEDDED_INDEX: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{index_file}\"));\n\
         pub const EMBEDDED_INDEX_GZIP: bool = {index_gz};\n\
         pub const EMBEDDED_STYLE: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{style_file}\"));\n\
         pub const EMBEDDED_STYLE_GZIP: bool = {style_gz};\n\
         pub const EMBEDDED_BOOT: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{boot_file}\"));\n\
         pub const EMBEDDED_BOOT_GZIP: bool = {boot_gz};\n\
         pub const EMBEDDED_GOAT_SVG: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{goat_svg_file}\"));\n\
         pub const EMBEDDED_GOAT_SVG_GZIP: bool = {goat_svg_gz};\n\
         pub const EMBEDDED_WASM: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{wasm_file}\"));\n\
         pub const EMBEDDED_WASM_GZIP: bool = {wasm_gz};\n\
         pub const HAS_EMBEDDED_WASM: bool = {has_wasm};\n\
         pub const REMOTE_ASSETS: bool = {thin_proxy_html};\n"
    );
    fs::write(out_dir.join("embedded_assets.rs"), generated).expect("write embedded_assets.rs");
}

fn pack_asset(src: Option<&Path>, name: &str, out_dir: &Path) -> (String, bool) {
    let Some(src_path) = src else {
        let empty_name = format!("{name}.empty");
        fs::write(out_dir.join(&empty_name), []).expect("write empty placeholder");
        return (empty_name, false);
    };

    if let Ok(output) = Command::new("gzip")
        .args(["-9", "-n", "-c"])
        .arg(src_path)
        .output()
    {
        if output.status.success() && !output.stdout.is_empty() {
            let gz_name = format!("{name}.gz");
            fs::write(out_dir.join(&gz_name), &output.stdout).expect("write gzipped asset");
            return (gz_name, true);
        }
    }

    let raw_name = format!("{name}.raw");
    let raw = fs::read(src_path).expect("read bundled web asset");
    fs::write(out_dir.join(&raw_name), raw).expect("write raw asset");
    (raw_name, false)
}

fn escape_js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_remote_bootstrap_html(asset_base: &str) -> String {
    let escaped_base = escape_js_string(asset_base);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>GSlicer</title>
  <style>body{{margin:0;background:#11151d;color:#e6edf3;font:1rem/1.5 system-ui,sans-serif;display:grid;place-items:center;min-height:100vh}}</style>
</head>
<body>
  <p id="boot-msg">Loading GSlicer…</p>
  <script>
    (async()=>{{"use strict";
      const base="{escaped_base}";
      window.GSLICER_CONFIG={{proxy:true,assetBase:base}};
      try{{
        const r=await fetch(base+"/index.html");
        if(!r.ok)throw new Error("HTTP "+r.status);
        const doc=new DOMParser().parseFromString(await r.text(),"text/html");
        const rw=(sel,attr)=>doc.querySelectorAll(sel).forEach(el=>{{
          const v=el.getAttribute(attr);
          if(v&&v.startsWith("/")&&!v.startsWith("//"))el.setAttribute(attr,base+v);
        }});
        rw("link[href^='/']","href");
        rw("img[src^='/'],source[src^='/']","src");
        const scripts=Array.from(doc.querySelectorAll("script"));
        for(const s of scripts)s.remove();
        document.head.replaceChildren(...doc.head.childNodes);
        document.body.replaceChildren(...doc.body.childNodes);
        for(const s of scripts){{
          const el=document.createElement("script");
          for(const a of s.attributes){{
            let v=a.value;
            if(a.name==="src"&&v.startsWith("/")&&!v.startsWith("//"))v=base+v;
            el.setAttribute(a.name,v);
          }}
          if(s.textContent)el.textContent=s.textContent;
          document.body.appendChild(el);
        }}
      }}catch(e){{
        const m=document.getElementById("boot-msg");
        if(m)m.textContent="Failed to load GSlicer from "+base+": "+(e&&e.message?e.message:e);
      }}
    }})();
  </script>
</body>
</html>
"#
    )
}
