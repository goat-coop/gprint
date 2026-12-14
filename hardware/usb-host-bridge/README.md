# GPrint USB-Host Bridge (`CH32V203C8T6` + `ESP32-C6-WROOM-1U`)

This board is designed to connect USB printers to GPrint over Wi-Fi 6. The ESP32-C6 runs the network bridge and communicates over UART with the CH32V203 USB host. Firmware for the CH32V203 is planned.

Compacted to **`50 mm × 35 mm`** (`1,750 mm²`, 2-layer OSH Park 6-mil/15-mil compatible) with all SMD parts on `F.Cu` only (`0603` passives/LEDs, `0805` bulk capacitors, perimeter-castellated `ESP32-C6-WROOM-1U`) and paired with a **3D-printable solder-paste stencil card** (`stencil/stencil_top.stl`).

---

## 1. Key Components

| Ref | Part | Package | Purpose |
| :--- | :--- | :--- | :--- |
| `U1` | `ESP32-C6-WROOM-1U` (`C5744943`) | Module (18.0 × 19.2 mm, U.FL) | Wi-Fi 6 HTTP/WebSocket proxy (`gprint-esp32c6`), native USB-C flashing |
| `U2` | `CH32V203C8T6` (`C3001172`) | LQFP-48 (7 × 7 mm, 0.5 mm pitch) | RISC-V USB 2.0 Full-Speed Host (`USBFS` on `PB6/PB7`) + 8 MHz HSE crystal |
| `U3` | `AP2112K-3.3` (`C51118`) | SOT-23-5 (`1:VIN`, `2:GND`, `3:EN`, `4:NC`, `5:VOUT`) | 5V -> 3.3V 600 mA ceramic-stable LDO regulator |
| `U4` | `SY6280AAC` (`C73292`) | SOT-23-5 (`1:OUT`, `2:GND`, `3:ISET`, `4:EN`, `5:IN`) | Current-limited 5V VBUS power switch for USB-A printer port (`~1 A` limit via `6.8 kΩ` `R_SET`). The `AP2171WG-7` does not drop in because its limit is fixed and pin 3 is a fault flag. |
| `U5`, `U6` | `USBLC6-2SC6` (`C7519`) | SOT-23-6 | ESD protection for USB-C and USB-A data lines |
| `Y1` | `8 MHz` Crystal (`±20 ppm`, `C115962`) | SMD 3225 (4-pad) | Precision HSE clock for `CH32V203C8T6` USB Host (`±0.25%` USB 2.0 spec) |
| `SW1`, `SW2` | `KMR231GLFS` (`C2936222`) | SMD 4.2 × 2.8 mm | Compact `ESP32-C6` Reset (`SW1`) and Boot (`SW2`) switches |
| `J1` | USB-C 16-pin Receptacle (`C165948`) | SMD + 4× THT shield | 5V power input + `ESP32-C6` native USB Serial/JTAG (`GPIO12/13`) |
| `J2` | USB-A Host Receptacle (`C2345`) | THT right-angle | Downstream USB Host port for 3D printer (`CH340`/`CP2102`/`FT232`/CDC-ACM) |
| `J4` | 4-pin 2.54 mm Header | THT | `CH32V203` SWD programming (`1:3V3`, `2:SWDIO`, `3:SWCLK`, `4:GND`) |
| `J5` | 3-pin 2.54 mm Header | THT | `ESP32-C6` UART0 debug (`1:TXD0`, `2:RXD0`, `3:GND`) |
| `H1..H4` | M2.5 Mounting Holes | `2.7 mm` drill / `4.4 mm` pad | Four corner M2.5 standoffs grounded to `GND` |

---

## 2. Pin Mapping

### `ESP32-C6-WROOM-1U` (`U1`)

Inter-chip signals to `U2` use right-side non-strapping pins (`GPIO19..23`) facing `U2` directly instead of left-side strapping pins (`GPIO4/5`).

| Module Pin | Signal | Connected To | Notes |
| :--- | :--- | :--- | :--- |
| `1`, `28`, `29` | `GND` | Ground plane | Thermal pad (`29`) stitched to `B.Cu` ground |
| `2` | `3V3` | `+3V3` | `10 µF` + `100 nF` decoupling at pin |
| `3` | `EN` | `SW_RST` + `10 kΩ` pull-up + `1 µF` to `GND` | Reset button |
| `10` | `GPIO8` | `10 kΩ` pull-up to `+3V3` | Boot strapping pin |
| `13` | `GPIO12` | `J1` USB-C `D-` (via `22 Ω` + `U5`) | Native USB Serial/JTAG `D-` |
| `14` | `GPIO13` | `J1` USB-C `D+` (via `22 Ω` + `U5`) | Native USB Serial/JTAG `D+` |
| `15` | `GPIO9` | `SW_BOOT` + `10 kΩ` pull-up to `+3V3` | Hold during reset for ROM bootloader |
| `16` | `GPIO18` | `D2` Green LED (`1 kΩ` to `GND`) | Status LED |
| `17` | `GPIO19` | `CH32_UART_RX` (`U2.PA9` via `33 Ω`) | `ESP32` RX <- `CH32` `USART1_TX` |
| `18` | `GPIO20` | `CH32_UART_TX` (`U2.PA10` via `33 Ω`) | `ESP32` TX -> `CH32` `USART1_RX` |
| `19` | `GPIO21` | `CH32_IRQ` (`U2.PA0`) | Optional ready/flow-control signal |
| `20` | `GPIO22` | `CH32_NRST` (`U2.NRST`) | Allows `ESP32-C6` to reset `CH32V203` |
| `21` | `GPIO23` | `CH32_BOOT0` (`U2.BOOT0` + `10 kΩ` pull-down) | Allows `ESP32-C6` to enter `CH32V203` UART ISP mode |
| `24` | `U0RXD/GPIO17` | `J5` Pin 2 (`RXD0`) | Optional UART0 debug |
| `25` | `U0TXD/GPIO16` | `J5` Pin 1 (`TXD0`) | Optional UART0 debug |

### `CH32V203C8T6` (`U2`, LQFP-48)

| LQFP-48 Pin | Signal | Connected To | Notes |
| :--- | :--- | :--- | :--- |
| `1` | `VBAT` | `+3V3` | Tied to `3V3` |
| `5`, `6` | `OSC_IN`, `OSC_OUT` | `Y1` `8 MHz` crystal + `18 pF` caps (`C9`, `C10`) | Required for `±0.25%` USB Host clock |
| `7` | `NRST` | `U1.GPIO22` + `10 kΩ` pull-up + `100 nF` | Active-low reset |
| `8`, `23`, `35`, `47` | `VSSA`, `VSS_1..3` | `GND` | All ground pins connected |
| `9`, `24`, `36`, `48` | `VDDA`, `VDD_IO_1`, `VDD_2`, `VDD_IO_3` | `+3V3` | `100 nF` decoupling near each pair |
| `10` | `PA0` | `CH32_IRQ` (`U1.GPIO21`) | Handshake / status line |
| `20` | `PB2 (BOOT1)` | `10 kΩ` pull-down to `GND` | Boot1 low |
| `29` | `PA8` | `U4.EN` (`SY6280` VBUS enable) + `10 kΩ` pull-down | Controls 5V power to USB-A printer |
| `30` | `PA9 (USART1_TX)` | `U1.GPIO19` via `33 Ω` | UART bridge to ESP32-C6 |
| `31` | `PA10 (USART1_RX)` | `U1.GPIO20` via `33 Ω` | UART bridge from ESP32-C6 |
| `34` | `PA13 (SWDIO)` | `J4` Pin 2 (`SWDIO`) | WCH-Link programming |
| `37` | `PA14 (SWCLK)` | `J4` Pin 3 (`SWCLK`) | WCH-Link programming |
| `42` | `PB6 (USBFS_DM)` | `J2` USB-A `D-` (via `22 Ω` + `U6`) | USB 2.0 FS Host `D-` |
| `43` | `PB7 (USBFS_DP)` | `J2` USB-A `D+` (via `22 Ω` + `U6`) | USB 2.0 FS Host `D+` |
| `44` | `BOOT0` | `U1.GPIO23` + `10 kΩ` pull-down to `GND` | Normal flash boot when `GPIO23` low; UART ISP when held high across reset |

---

## 3. Fabrication & 3D-Printed Solder-Paste Stencil

- **PCB Fabrication (`gerbers/`):** Standard 2-layer FR4, `1.6 mm` thickness, `1 oz` copper, **`50 mm × 35 mm`** (`0.18 mm` min trace, `0.1524 mm` / `6 mil` min clearance, `0.28 mm` min via drill, `0.381 mm` / `15 mil` edge keepout). Zip the contents of `gerbers/` and upload to OSH Park / JLCPCB / PCBWay.
- **3D-Printed Solder-Paste Stencil (`stencil/stencil_top.stl`):**
  - The STL includes a **`0.15 mm` stencil membrane** with apertures matching `F.Paste` plus a **`1.6 mm` raised perimeter alignment lip** so the PCB snaps into the card and stays locked while you squeegee solder paste.
  - **Slicing tips:** Use `0.10 mm` or `0.15 mm` layer height (1–2 layers for the membrane), `0.2 mm` nozzle if available (or `0.4 mm` nozzle with Arachne perimeter generator enabled in PrusaSlicer/OrcaSlicer), `100%` infill, no elephant-foot compensation on the first layer (or `-0.05 mm` if apertures close up).
- **DIY Reflow Order:**
  1. Place the PCB into `stencil_top.stl` and squeegee SnBi or Sn63/Pb37 paste across all SMD pads.
  2. Place all top-side SMD parts (`U1`..`U6`, `Y1`, `J1`, `SW1`, `SW2`, `0805` bulk caps, `0603` resistors/caps/LEDs).
  3. Reflow in your DIY oven.
  4. Hand-solder the THT connectors (`J2` USB-A, `J4` SWD, `J5` UART0) and attach the U.FL external antenna pigtail to `U1`.

The board design, generator, and fabrication files are licensed under [AGPL-3.0-or-later](../../LICENSE.md). The KiCad and fabrication files retain their original GSlicer design identifiers.
