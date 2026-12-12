<img src="assets/goat.svg" alt="Goat logo" width="88">

# GPrint

GPrint bridges a web browser to a 3D printer. The browser opens a WebSocket to GPrint, and GPrint streams printer commands, job data, and replies over a TCP connection to the printer. It runs on an ESP32-C6 or as a host process. Connected browsers share printer status, including job progress and whether a finished print still needs to be cleared from the bed.

The USB-host bridge board is part of this package. Its design pairs the ESP32-C6 with a CH32V203 to reach printers that only have USB. The current firmware implements the network bridge. The CH32V203 USB transport and, longer term, firmware that controls a 3D printer directly are future work.

## Prerequisites

- Rust 1.88 or later through `rustup`. The ESP32-C6 dependencies set that minimum.
- `gzip` on the build machine. The build compresses the embedded pages with it and embeds them uncompressed if it is missing.
- For the ESP32-C6, the `riscv32imac-unknown-none-elf` target and `espflash` 4.x. Earlier `espflash` releases cannot read the application descriptor the firmware embeds.

```sh
rustup target add riscv32imac-unknown-none-elf
cargo install espflash --locked
```

On Linux, your account needs access to the board's serial port. Most distributions grant it to the `dialout` group, which takes effect at your next login.

```sh
sudo usermod -aG dialout "$USER"
```

## Run the host bridge

From the repository root, start the bridge and register a LAN printer. Substitute the printer's address and TCP port.

```sh
cargo run --locked --features host -- --bind 127.0.0.1:8080 \
  --printer 'adv3:Workshop printer:Adventurer 3 Lite:flashforge:192.168.1.50:8899'
```

To build a standalone binary instead, run `cargo build --locked --release --features host`. The result is `target/release/gprint` and accepts the same options.

Open `http://127.0.0.1:8080/` to see the registered printers and their live status. Omit `--printer` to start with an empty list, or repeat it for additional printers. The default page and goat logo are embedded and work offline.

### Connect a browser client

Connect to `/ws` on the bridge. The first JSON message is a `printers_snapshot`. To open a control channel to the printer registered above, send this text message.

```json
{"type":"open_channel","channel_id":1,"printer_id":"adv3","purpose":"control"}
```

After `channel_opened`, send binary WebSocket messages with a two-byte, big-endian channel ID followed by the printer's native protocol bytes. Replies use the same framing. An upload channel also accepts a filename and total byte count so the bridge can report progress. The wire types and the host test with a simulated FlashForge printer give complete examples. [Protocol definitions](src/state.rs) · [Integration tests](tests/websocket_proxy.rs)

### Use the GSlicer client

The host can serve a built GSlicer web bundle with `--web /path/to/bundle`. Use `--wasm /path/to/gslicer.wasm` to supply its WebAssembly module separately. GPrint preserves the `/gslicer.wasm` route and the `GSLICER_CONFIG` setting used by that client.

For a firmware build with the original GSlicer client, place a `gslicer.wasm` built from GSlicer revision `384f0b21e273` in `assets/gslicer/` before building. Later GSlicer revisions load a separate MicroPython module and need a newer `boot.js`. Alternatively, set `ASSET_BASE_URL` at build time to a server hosting the matching client assets with cross-origin module loading enabled. In that mode the bridge serves the HTML and the browser downloads the client assets from that server.

## Build for ESP32-C6

The firmware joins your Wi-Fi network as a station so browsers can reach it, and it runs a WPA2 access point for printers. Printers on the access point get an address from the bridge's DHCP server in `192.168.4.10`–`192.168.4.25` and have no route to the internet. The bridge picks each printer's address from a hash of its MAC address, so a printer normally keeps its address across restarts.

```sh
WIFI_SSID='Home network' WIFI_PASS='home-password' \
AP_SSID='GPrint' AP_PASS='printer-ap-password' \
  cargo build --locked --release --features esp32c6 \
  --target riscv32imac-unknown-none-elf --bin gprint-esp32c6
```

`AP_SSID` defaults to `UpStart 3D Printers`. `AP_PASS` is required and must be 8–63 characters. The repository ships no default because anyone who knows it can join the printer network and reach your LAN through the bridge. Set `AP_PASS=''` to build an open access point on purpose. The build rejects SSIDs longer than 32 bytes and passwords the radio would refuse. Leave `WIFI_SSID` unset to run the access point alone. Browsers then join it and open `http://192.168.4.1/`.

The settings are compiled into the firmware. Changing any of them requires a rebuild and a reflash. Cargo reruns the build script when one of these variables changes.

### Flash the firmware

Connect the board's USB port. Run `espflash list-ports` to find its serial port. On Linux, boards with the ESP32-C6's built-in USB serial interface appear as `/dev/ttyACM0`, and boards with a separate USB-to-UART chip appear as `/dev/ttyUSB0`. Then flash the image, substituting the port.

```sh
espflash flash --monitor --chip esp32c6 --port /dev/ttyACM0 \
  target/riscv32imac-unknown-none-elf/release/gprint-esp32c6
```

`espflash` writes the bootloader, partition table, and application in one step, resets the board, and opens the serial monitor. Press Ctrl+C to leave the monitor. Run `espflash monitor --port /dev/ttyACM0` to reopen the log later without flashing. If the board was running other firmware and fails to boot, run `espflash erase-flash --port /dev/ttyACM0` and flash again.

The serial log prints the station address, for example `GPrint ready at http://192.168.1.40/`, and a `DHCP ACK` line with the address and MAC address of each printer that joins. Browsers on your network can also use `http://gprint.local/`. Use `MDNS_HOST` to change the hostname.

Open the bridge in a browser and use the form to register each printer by the address from its `DHCP ACK` line. The bridge keeps the list in memory only. To register a printer at every boot, set `PRINTER_HOST` and optionally `PRINTER_PORT` (default `8899`), `PRINTER_NAME`, and `PRINTER_DRIVER` (default `flashforge`) when building.

The ESP32-C6 has one radio. Once the station joins your network, the access point moves to that network's channel and printers briefly reconnect. `AP_CHANNEL` (1–13, default 1) sets the channel before then and in builds without a station. Set it to your network's channel to avoid the move.

### Seeed Studio XIAO ESP32C6

The XIAO has an RF switch between its ceramic antenna and its U.FL connector. Build with `XIAO_ANTENNA=external` to use an antenna on the U.FL connector, or `XIAO_ANTENNA=internal` to select the ceramic antenna explicitly. The firmware then drives GPIO3 low to power the switch and sets GPIO14 to choose the antenna, as described in Seeed's XIAO ESP32C6 guide. Leave the variable unset on other boards so the firmware does not touch those pins. Avoid using GPIO3 and GPIO14 on a breadboard when the variable is set.

```sh
XIAO_ANTENNA=external WIFI_SSID='Home network' WIFI_PASS='home-password' \
AP_PASS='printer-ap-password' \
  cargo build --locked --release --features esp32c6 \
  --target riscv32imac-unknown-none-elf --bin gprint-esp32c6
```

The XIAO's USB-C port powers the board and carries the serial log and flashing. If `espflash` cannot connect, hold BOOT (GPIO9) while plugging in USB, then flash again.

### Embed in an ESP-IDF project

The `freertos` feature provides FreeRTOS and LwIP bindings. Add `freertos-runtime` to supply the allocator and panic handler when building the static library.

```sh
cargo rustc --locked --lib --release --features freertos-runtime \
  --target riscv32imac-unknown-none-elf --crate-type staticlib
```

Add this repository to `EXTRA_COMPONENT_DIRS`. The component links `libgprint.a` from `target/riscv32imac-unknown-none-elf/release/`, so build the library before configuring the ESP-IDF project, and rebuild it after each change to GPrint. Include `gprint.h` to register a printer with `gprint_register_printer` and start the server with `gprint_freertos_start`. [C interface](include/gprint.h)

Then build and flash from the ESP-IDF project directory with ESP-IDF's environment loaded, substituting the serial port.

```sh
idf.py set-target esp32c6
idf.py -p /dev/ttyACM0 build flash monitor
```

`idf.py` flashes its own bootloader and partition table. The ESP-IDF project, not GPrint, sets up Wi-Fi in this mode.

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
