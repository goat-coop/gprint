<img src="assets/goat.svg" alt="Goat logo" width="88">

# GPrint

GPrint bridges a web browser to a 3D printer. The browser opens a WebSocket to GPrint, and GPrint streams printer commands, job data, and replies over a TCP connection to the printer. It runs on an ESP32-C6 or as a host process. Connected browsers share printer status, including job progress and whether a finished print still needs to be cleared from the bed.

The USB-host bridge board is part of this package. Its design pairs the ESP32-C6 with a CH32V203 to reach printers that only have USB. The current firmware implements the network bridge. The CH32V203 USB transport and, longer term, firmware that controls a 3D printer directly are future work.

## Run the host bridge

From the repository root, start the bridge and register a LAN printer. Substitute the printer's address and TCP port.

```sh
cargo run --locked --features host -- --bind 127.0.0.1:8080 \
  --printer 'adv3:Workshop printer:Adventurer 3 Lite:flashforge:192.168.1.50:8899'
```

Open `http://127.0.0.1:8080/` to see the registered printers and their live status. Omit `--printer` to start with an empty list, or repeat it for additional printers. The default page and goat logo are embedded and work offline.

### Connect a browser client

Connect to `/ws` on the bridge. The first JSON message is a `printers_snapshot`. To open a control channel to the printer registered above, send this text message.

```json
{"type":"open_channel","channel_id":1,"printer_id":"adv3","purpose":"control"}
```

After `channel_opened`, send binary WebSocket messages with a two-byte, big-endian channel ID followed by the printer's native protocol bytes. Replies use the same framing. An upload channel also accepts a filename and total byte count so the bridge can report progress. The wire types and the host test with a simulated FlashForge printer give complete examples. [Protocol definitions](src/state.rs) · [Integration tests](tests/websocket_proxy.rs)

### Use the GSlicer client

The host can serve a built GSlicer web bundle with `--web /path/to/bundle`. Use `--wasm /path/to/gslicer.wasm` to supply its WebAssembly module separately. GPrint preserves the `/gslicer.wasm` route and the `GSLICER_CONFIG` setting used by that client.

For a firmware build with the original GSlicer client, place a matching `gslicer.wasm` in `assets/gslicer/` before building. Alternatively, set `ASSET_BASE_URL` at build time to a server hosting the matching client assets with cross-origin module loading enabled. In that mode the bridge serves the HTML and the browser downloads the client assets from that server.

## Build for ESP32-C6

```sh
rustup target add riscv32imac-unknown-none-elf
AP_SSID='GPrint' AP_PASS='your-ap-password' \
  cargo build --locked --release --features esp32c6 \
  --target riscv32imac-unknown-none-elf --bin gprint-esp32c6
```

With `espflash` installed, flash the resulting image to your board, substituting its serial port.

```sh
espflash flash --monitor --port /dev/ttyACM0 \
  target/riscv32imac-unknown-none-elf/release/gprint-esp32c6
```

Connect to the board's access point and open `http://192.168.4.1/`. To also join an existing Wi-Fi network, set `WIFI_SSID` and `WIFI_PASS` when building. The default mDNS hostname is `gprint.local`. Use `MDNS_HOST` to change it. Set `PRINTER_HOST` and optionally `PRINTER_PORT`, `PRINTER_NAME`, and `PRINTER_DRIVER` to register a LAN printer at startup.

### Embed in an ESP-IDF project

The `freertos` feature provides FreeRTOS and LwIP bindings. Add `freertos-runtime` to supply the allocator and panic handler when building the static library.

```sh
cargo rustc --locked --lib --release --features freertos-runtime \
  --target riscv32imac-unknown-none-elf --crate-type staticlib
```

Add this repository to `EXTRA_COMPONENT_DIRS`. The component links `libgprint.a`. Include `gprint.h` to register a printer with `gprint_register_printer` and start the server with `gprint_freertos_start`. [C interface](include/gprint.h)

## Hardware

The board directory contains the Python design generator, KiCad files, copper and mask layers, drill file, bill of materials, placement list, board previews, and printable solder-paste stencil. The board guide documents the USB and UART pin mappings and assembly sequence. [Board guide](hardware/usb-host-bridge/README.md) · [Top view](hardware/usb-host-bridge/previews/pcb_top.svg)

## Development

```sh
cargo check --locked --lib --target riscv32imac-unknown-none-elf
cargo test --locked --features host
```

The first command checks the shared `no_std` library. The host suite exercises HTTP serving, WebSocket framing, printer status broadcasts, and uploads using loopback sockets.

## Origins and license

GPrint began as the `gslicer-proxy/` and `hardware/` directories of GSlicer. The initial import comes from revision `384f0b21e273` and includes the goat logo and the browser assets used by the proxy. The original development history is available in the [gslicer-proxy repository](https://github.com/goat-coop/gslicer-proxy).

The software and hardware designs, including the generator and fabrication files, are licensed under the GNU Affero General Public License, version 3 or later. [License](LICENSE.md)
