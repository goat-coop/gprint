#!/usr/bin/env python3
"""Generate schematic, PCB, Gerbers, drill, BOM, CPL, STL stencil, and SVG previews
for the GSlicer USB-Host Bridge (ESP32-C6-WROOM-1U + CH32V203C8T6).
"""

import csv
import heapq
import math
import os
import struct
import uuid
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Set, Tuple

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
BOARD_W = 66.0
BOARD_H = 50.0
CORNER_R = 2.0

# Design rules (mm)
GRID = 0.25
GW = int(round(BOARD_W / GRID))
GH = int(round(BOARD_H / GRID))
TRACE_SIG = 0.22
TRACE_PWR = 0.35
TRACE_USB = 0.25
VIA_OD = 0.60
VIA_DRILL = 0.30


def uid() -> str:
    return str(uuid.uuid4())


@dataclass
class Pad:
    num: str
    x: float
    y: float
    w: float
    h: float
    shape: str = "rect"
    kind: str = "smd"
    drill: float = 0.0
    layers: Tuple[str, ...] = ("F.Cu", "F.Paste", "F.Mask")
    net: str = ""
    paste_shrink: float = 0.0


@dataclass
class Component:
    ref: str
    value: str
    footprint: str
    x: float
    y: float
    rot: float = 0.0
    pads: List[Pad] = field(default_factory=list)
    body_w: float = 0.0
    body_h: float = 0.0
    smd_only: bool = True
    lcsc: str = ""
    desc: str = ""

    def world_pad(self, p: Pad) -> Tuple[float, float, float, float]:
        rad = math.radians(-self.rot)
        wx = self.x + p.x * math.cos(rad) - p.y * math.sin(rad)
        wy = self.y + p.x * math.sin(rad) + p.y * math.cos(rad)
        if int(round(self.rot)) % 180 == 90:
            return wx, wy, p.h, p.w
        return wx, wy, p.w, p.h


@dataclass
class Track:
    x1: float
    y1: float
    x2: float
    y2: float
    w: float
    layer: str
    net: str


@dataclass
class Via:
    x: float
    y: float
    net: str
    od: float = VIA_OD
    drill: float = VIA_DRILL


# ---------------------------------------------------------------------------
# Footprints
# ---------------------------------------------------------------------------

def fp_esp32_c6_wroom_1u() -> List[Pad]:
    """Exact land pattern from espressif/kicad-libraries ESP32-C6-WROOM-1U.kicad_mod."""
    pads: List[Pad] = []
    for i in range(14):
        y = round(-8.26 + i * 1.27, 2)
        pads.append(Pad(str(i + 1), -8.75, y, 1.5, 0.9))
    for i in range(14):
        y = round(8.25 - i * 1.27, 2)
        pads.append(Pad(str(15 + i), 8.75, y, 1.5, 0.9))
    for px in (-2.755, -1.505, -0.255):
        for py in (-3.79, -2.54, -1.29):
            pads.append(Pad("29", px, py, 0.8, 0.8, paste_shrink=0.05))
    return pads


def fp_lqfp48() -> List[Pad]:
    """LQFP-48 7x7 mm body, 0.5 mm pitch, 0.28x1.2 mm pads."""
    pads: List[Pad] = []
    for i in range(12):
        pads.append(Pad(str(i + 1), -4.35, round(-2.75 + i * 0.5, 3), 1.2, 0.28))
    for i in range(12):
        pads.append(Pad(str(13 + i), round(-2.75 + i * 0.5, 3), 4.35, 0.28, 1.2))
    for i in range(12):
        pads.append(Pad(str(25 + i), 4.35, round(2.75 - i * 0.5, 3), 1.2, 0.28))
    for i in range(12):
        pads.append(Pad(str(37 + i), round(2.75 - i * 0.5, 3), -4.35, 0.28, 1.2))
    return pads


def fp_0805() -> List[Pad]:
    return [Pad("1", -0.95, 0.0, 1.0, 1.3), Pad("2", 0.95, 0.0, 1.0, 1.3)]


def fp_sot223() -> List[Pad]:
    return [
        Pad("1", -2.3, 3.15, 1.2, 2.0),
        Pad("2", 0.0, 3.15, 1.2, 2.0),
        Pad("3", 2.3, 3.15, 1.2, 2.0),
        Pad("4", 0.0, -3.15, 3.6, 2.2),
    ]


def fp_sot23_5() -> List[Pad]:
    return [
        Pad("1", -0.95, 1.3, 0.6, 1.1),
        Pad("2", 0.0, 1.3, 0.6, 1.1),
        Pad("3", 0.95, 1.3, 0.6, 1.1),
        Pad("4", 0.95, -1.3, 0.6, 1.1),
        Pad("5", -0.95, -1.3, 0.6, 1.1),
    ]


def fp_sot23_6() -> List[Pad]:
    return [
        Pad("1", -0.95, 1.3, 0.6, 1.1),
        Pad("2", 0.0, 1.3, 0.6, 1.1),
        Pad("3", 0.95, 1.3, 0.6, 1.1),
        Pad("4", 0.95, -1.3, 0.6, 1.1),
        Pad("5", 0.0, -1.3, 0.6, 1.1),
        Pad("6", -0.95, -1.3, 0.6, 1.1),
    ]


def fp_xtal_3225() -> List[Pad]:
    return [
        Pad("1", -1.1, 0.85, 1.2, 0.95),
        Pad("2", 1.1, 0.85, 1.2, 0.95),
        Pad("3", 1.1, -0.85, 1.2, 0.95),
        Pad("4", -1.1, -0.85, 1.2, 0.95),
    ]


def fp_tact_smd() -> List[Pad]:
    return [Pad("1", -3.1, 0.0, 1.4, 1.8), Pad("2", 3.1, 0.0, 1.4, 1.8)]


def fp_usbc_16p() -> List[Pad]:
    return [
        Pad("GND1", -3.20, -2.85, 0.60, 1.40),
        Pad("VBUS1", -2.40, -2.85, 0.55, 1.40),
        Pad("CC1", -1.25, -2.85, 0.30, 1.40),
        Pad("DN2", -0.75, -2.85, 0.30, 1.40),
        Pad("DP1", -0.25, -2.85, 0.30, 1.40),
        Pad("DN1", 0.25, -2.85, 0.30, 1.40),
        Pad("DP2", 0.75, -2.85, 0.30, 1.40),
        Pad("CC2", 1.25, -2.85, 0.30, 1.40),
        Pad("VBUS2", 2.40, -2.85, 0.55, 1.40),
        Pad("GND2", 3.20, -2.85, 0.60, 1.40),
        Pad("SH1", -4.32, -1.80, 1.8, 2.2, shape="oval", kind="thru_hole", drill=1.1,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH2", 4.32, -1.80, 1.8, 2.2, shape="oval", kind="thru_hole", drill=1.1,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH3", -4.32, 1.80, 1.8, 2.2, shape="oval", kind="thru_hole", drill=1.1,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH4", 4.32, 1.80, 1.8, 2.2, shape="oval", kind="thru_hole", drill=1.1,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
    ]


def fp_usba_host() -> List[Pad]:
    return [
        Pad("1", -3.5, -2.5, 1.6, 1.6, shape="circle", kind="thru_hole", drill=0.95,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("2", -1.0, -2.5, 1.6, 1.6, shape="circle", kind="thru_hole", drill=0.95,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("3", 1.0, -2.5, 1.6, 1.6, shape="circle", kind="thru_hole", drill=0.95,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("4", 3.5, -2.5, 1.6, 1.6, shape="circle", kind="thru_hole", drill=0.95,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH1", -6.57, 0.0, 2.8, 2.8, shape="circle", kind="thru_hole", drill=2.3,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH2", 6.57, 0.0, 2.8, 2.8, shape="circle", kind="thru_hole", drill=2.3,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
    ]


def fp_pin_header(n: int) -> List[Pad]:
    pads = []
    x0 = -((n - 1) * 2.54) / 2.0
    for i in range(n):
        pads.append(Pad(str(i + 1), round(x0 + i * 2.54, 3), 0.0, 1.7, 1.7,
                        shape="rect" if i == 0 else "circle", kind="thru_hole", drill=1.0,
                        layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")))
    return pads


def fp_mounting_hole() -> List[Pad]:
    return [Pad("1", 0.0, 0.0, 5.2, 5.2, shape="circle", kind="thru_hole", drill=3.2,
                layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask"))]


# ---------------------------------------------------------------------------
# Placement & Netlist
# ---------------------------------------------------------------------------

def build_design() -> List[Component]:
    comps: List[Component] = []

    for idx, (mx, my) in enumerate([(3.5, 3.5), (62.5, 3.5), (3.5, 46.5), (62.5, 46.5)], 1):
        c = Component(f"H{idx}", "MountingHole_M3", "MountingHole_3.2mm_M3", mx, my, 0,
                      fp_mounting_hole(), 5.2, 5.2, smd_only=False, desc="M3 mounting hole")
        c.pads[0].net = "GND"
        comps.append(c)

    u1 = Component("U1", "ESP32-C6-WROOM-1U", "Espressif:ESP32-C6-WROOM-1U",
                   17.0, 18.0, 0.0, fp_esp32_c6_wroom_1u(), 18.0, 19.2,
                   lcsc="C5744943", desc="ESP32-C6 Wi-Fi 6 module w/ U.FL")
    u1_nets = {
        "1": "GND", "2": "+3V3", "3": "ESP_EN", "4": "CH32_TX_R", "5": "CH32_RX_R",
        "6": "CH32_IRQ", "7": "CH32_NRST", "10": "ESP_IO8",
        "13": "ESP_DN", "14": "ESP_DP", "15": "ESP_BOOT", "16": "ESP_LED",
        "24": "ESP_RXD0", "25": "ESP_TXD0",
        "28": "GND", "29": "GND",
    }
    for p in u1.pads:
        p.net = u1_nets.get(p.num, "")
    comps.append(u1)

    u2 = Component("U2", "CH32V203C8T6", "Package_QFP:LQFP-48_7x7mm_P0.5mm",
                   43.5, 25.0, 0.0, fp_lqfp48(), 7.0, 7.0,
                   lcsc="C4924056", desc="CH32V203C8T6 RISC-V MCU w/ USBFS Host")
    u2_nets = {
        "1": "+3V3", "5": "OSC_IN", "6": "OSC_OUT", "7": "CH32_NRST",
        "8": "GND", "9": "+3V3", "10": "CH32_IRQ",
        "20": "CH32_BOOT1", "23": "GND", "24": "+3V3",
        "29": "VBUS_EN", "30": "CH32_TX", "31": "CH32_RX",
        "34": "SWDIO", "35": "GND", "36": "+3V3", "37": "SWCLK",
        "42": "HOST_DN", "43": "HOST_DP", "44": "CH32_BOOT0",
        "47": "GND", "48": "+3V3",
    }
    for p in u2.pads:
        p.net = u2_nets.get(p.num, "")
    comps.append(u2)

    u3 = Component("U3", "AMS1117-3.3", "Package_TO_SOT_SMD:SOT-223-3_TabPin2",
                   5.5, 34.0, 0.0, fp_sot223(), 6.5, 3.5,
                   lcsc="C6186", desc="3.3V 1A LDO Regulator")
    for p, n in zip(u3.pads, ["GND", "+3V3", "+5V", "+3V3"]):
        p.net = n
    comps.append(u3)

    u4 = Component("U4", "SY6280AAC", "Package_TO_SOT_SMD:SOT-23-5",
                   52.0, 14.5, 0.0, fp_sot23_5(), 2.9, 1.6,
                   lcsc="C73292", desc="5V USB Host current-limit switch")
    # SY6280AAC SOT-23-5 pinout per its datasheet: 1 OUT, 2 GND, 3 ISET, 4 EN, 5 IN.
    # IN takes +5V and OUT feeds the printer port, so swapping them back-feeds VBUS.
    for p, n in zip(u4.pads, ["VBUS_HOST", "GND", "VBUS_ISET", "VBUS_EN", "+5V"]):
        p.net = n
    comps.append(u4)

    u5 = Component("U5", "USBLC6-2SC6", "Package_TO_SOT_SMD:SOT-23-6",
                   14.5, 37.5, 0.0, fp_sot23_6(), 2.9, 1.6,
                   lcsc="C7519", desc="USB ESD protection (USB-C)")
    for p, n in zip(u5.pads, ["USBC_DN", "GND", "USBC_DP", "USBC_DP", "+5V", "USBC_DN"]):
        p.net = n
    comps.append(u5)

    u6 = Component("U6", "USBLC6-2SC6", "Package_TO_SOT_SMD:SOT-23-6",
                   52.5, 22.5, 0.0, fp_sot23_6(), 2.9, 1.6,
                   lcsc="C7519", desc="USB ESD protection (USB-A Host)")
    for p, n in zip(u6.pads, ["USBA_DN", "GND", "USBA_DP", "USBA_DP", "VBUS_HOST", "USBA_DN"]):
        p.net = n
    comps.append(u6)

    y1 = Component("Y1", "8MHz", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
                   33.5, 22.0, 0.0, fp_xtal_3225(), 3.2, 2.5,
                   lcsc="C115962", desc="8 MHz ±20ppm crystal")
    for p, n in zip(y1.pads, ["OSC_IN", "GND", "OSC_OUT", "GND"]):
        p.net = n
    comps.append(y1)

    j1 = Component("J1", "USB_C_Receptacle_USB2.0", "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
                   17.0, 46.2, 0.0, fp_usbc_16p(), 9.0, 7.3, smd_only=False,
                   lcsc="C165948", desc="USB-C 5V + ESP32-C6 native USB")
    j1_nets = {
        "GND1": "GND", "GND2": "GND", "SH1": "GND", "SH2": "GND", "SH3": "GND", "SH4": "GND",
        "VBUS1": "+5V", "VBUS2": "+5V", "CC1": "CC1", "CC2": "CC2",
        "DP1": "USBC_DP", "DP2": "USBC_DP", "DN1": "USBC_DN", "DN2": "USBC_DN",
    }
    for p in j1.pads:
        p.net = j1_nets[p.num]
    comps.append(j1)

    j2 = Component("J2", "USB_A_Host", "Connector_USB:USB_A_Horizontal_THT",
                   60.5, 25.0, 90.0, fp_usba_host(), 14.0, 10.0, smd_only=False,
                   lcsc="C2345", desc="USB-A Host port for 3D printer")
    j2_nets = {"1": "VBUS_HOST", "2": "USBA_DN", "3": "USBA_DP", "4": "GND", "SH1": "GND", "SH2": "GND"}
    for p in j2.pads:
        p.net = j2_nets[p.num]
    comps.append(j2)

    j4 = Component("J4", "CH32_SWD_4P", "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical",
                   52.0, 44.5, 0.0, fp_pin_header(4), 10.2, 2.54, smd_only=False,
                   desc="CH32V203 SWD (3V3,SWDIO,SWCLK,GND)")
    for p, n in zip(j4.pads, ["+3V3", "SWDIO", "SWCLK", "GND"]):
        p.net = n
    comps.append(j4)

    j5 = Component("J5", "ESP_UART0_3P", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
                   34.0, 44.5, 0.0, fp_pin_header(3), 7.62, 2.54, smd_only=False,
                   desc="ESP32-C6 UART0 (TXD0,RXD0,GND)")
    for p, n in zip(j5.pads, ["ESP_TXD0", "ESP_RXD0", "GND"]):
        p.net = n
    comps.append(j5)

    sw1 = Component("SW1", "SW_RST", "Button_Switch_SMD:SW_SPST_PTS645",
                    4.0, 14.0, 90.0, fp_tact_smd(), 6.0, 3.5, desc="ESP32-C6 Reset")
    sw1.pads[0].net, sw1.pads[1].net = "ESP_EN", "GND"
    comps.append(sw1)

    sw2 = Component("SW2", "SW_BOOT", "Button_Switch_SMD:SW_SPST_PTS645",
                    4.0, 23.0, 90.0, fp_tact_smd(), 6.0, 3.5, desc="ESP32-C6 Boot")
    sw2.pads[0].net, sw2.pads[1].net = "ESP_BOOT", "GND"
    comps.append(sw2)

    def add_0805(ref: str, val: str, x: float, y: float, rot: float, n1: str, n2: str, desc: str = ""):
        fp = "Resistor_SMD:R_0805_2012Metric" if ("R" in val or "k" in val) else "Capacitor_SMD:C_0805_2012Metric"
        c = Component(ref, val, fp, x, y, rot, fp_0805(), 2.0, 1.25, desc=desc)
        c.pads[0].net, c.pads[1].net = n1, n2
        comps.append(c)

    add_0805("R1", "5.1k", 10.2, 41.5, 90.0, "CC1", "GND", "USB-C CC1 5.1k")
    add_0805("R2", "5.1k", 24.5, 41.5, 90.0, "CC2", "GND", "USB-C CC2 5.1k")
    add_0805("R3", "22R", 10.5, 32.0, 0.0, "ESP_DN", "USBC_DN", "ESP32 USB D- 22R")
    add_0805("R4", "22R", 10.5, 34.5, 0.0, "ESP_DP", "USBC_DP", "ESP32 USB D+ 22R")
    add_0805("R5", "22R", 46.5, 16.0, 90.0, "HOST_DN", "USBA_DN", "USB Host D- 22R")
    add_0805("R6", "22R", 43.5, 16.0, 90.0, "HOST_DP", "USBA_DP", "USB Host D+ 22R")
    add_0805("R7", "10k", 4.0, 8.0, 0.0, "+3V3", "ESP_EN", "ESP32 EN pull-up")
    add_0805("R8", "10k", 29.5, 10.5, 0.0, "+3V3", "ESP_BOOT", "ESP32 IO9 pull-up")
    add_0805("R9", "10k", 29.5, 13.0, 0.0, "+3V3", "ESP_IO8", "ESP32 IO8 pull-up")
    add_0805("R12", "33R", 31.0, 15.5, 0.0, "CH32_TX_R", "CH32_TX", "UART TX 33R")
    add_0805("R13", "33R", 31.0, 18.0, 0.0, "CH32_RX_R", "CH32_RX", "UART RX 33R")
    add_0805("R14", "10k", 33.5, 29.0, 0.0, "+3V3", "CH32_NRST", "CH32 NRST pull-up")
    add_0805("R15", "10k", 39.5, 14.5, 90.0, "CH32_BOOT0", "GND", "CH32 BOOT0 pull-down")
    add_0805("R16", "10k", 44.5, 33.5, 90.0, "CH32_BOOT1", "GND", "CH32 BOOT1 pull-down")
    add_0805("R17", "10k", 52.0, 31.0, 0.0, "VBUS_EN", "GND", "VBUS_EN pull-down")
    add_0805("R18", "6.8k", 56.5, 12.5, 0.0, "VBUS_ISET", "GND", "SY6280 ~1A limit")
    add_0805("R19", "1k", 29.5, 31.0, 0.0, "+3V3", "LED_PWR_A", "PWR LED 1k")
    add_0805("R20", "1k", 29.5, 34.0, 0.0, "ESP_LED", "LED_STS_A", "Status LED 1k")

    d1 = Component("D1", "LED_RED", "LED_SMD:LED_0805_2012Metric", 29.5, 37.0, 0.0, fp_0805(), 2.0, 1.25, desc="Power LED")
    d1.pads[0].net, d1.pads[1].net = "LED_PWR_A", "GND"
    comps.append(d1)
    d2 = Component("D2", "LED_GRN", "LED_SMD:LED_0805_2012Metric", 29.5, 40.0, 0.0, fp_0805(), 2.0, 1.25, desc="Status LED")
    d2.pads[0].net, d2.pads[1].net = "LED_STS_A", "GND"
    comps.append(d2)

    add_0805("C1", "10uF", 4.5, 41.5, 90.0, "+5V", "GND", "LDO input 10uF")
    add_0805("C2", "22uF", 7.8, 41.5, 90.0, "+3V3", "GND", "LDO output 22uF")
    add_0805("C3", "10uF", 12.5, 7.5, 90.0, "+3V3", "GND", "ESP32 3V3 10uF")
    add_0805("C4", "100nF", 15.0, 7.5, 90.0, "+3V3", "GND", "ESP32 3V3 100nF")
    add_0805("C5", "1uF", 4.0, 28.0, 0.0, "ESP_EN", "GND", "ESP32 EN 1uF")
    add_0805("C6", "100nF", 36.5, 32.5, 90.0, "+3V3", "GND", "CH32 VDD1 100nF")
    add_0805("C7", "100nF", 52.0, 27.5, 0.0, "+3V3", "GND", "CH32 VDD2 100nF")
    add_0805("C8", "100nF", 37.5, 11.5, 90.0, "+3V3", "GND", "CH32 VDDA 100nF")
    add_0805("C9", "18pF", 33.5, 17.5, 90.0, "OSC_IN", "GND", "8MHz XTAL C1")
    add_0805("C10", "18pF", 33.5, 25.5, 90.0, "OSC_OUT", "GND", "8MHz XTAL C2")
    add_0805("C11", "100nF", 33.5, 32.5, 90.0, "CH32_NRST", "GND", "CH32 NRST 100nF")
    add_0805("C12", "22uF", 56.5, 17.0, 90.0, "VBUS_HOST", "GND", "USB Host VBUS 22uF")

    return comps


# ---------------------------------------------------------------------------
# 2-Layer Grid A* Autorouter (0.25 mm grid, zero-crossing guarantee)
# ---------------------------------------------------------------------------

def snap(v: float) -> int:
    return max(2, min(GW - 3 if v == v else 2, int(round(v / GRID))))


def route_board(comps: List[Component]) -> Tuple[List[Track], List[Via]]:
    tracks: List[Track] = []
    vias: List[Via] = []

    # 1. Pre-create fanout stubs for fine-pitch pads (LQFP-48 and USB-C) and GND vias
    # Map (c.ref, p.num) -> (layer, gx, gy) entry point on 0.25 mm grid
    entry_pts: Dict[Tuple[str, str], Tuple[int, int, int]] = {}  # (layer_idx 0=F,1=B, gx, gy)

    def add_seg(x1: float, y1: float, x2: float, y2: float, w: float, layer: str, net: str):
        if abs(x1 - x2) > 1e-4 or abs(y1 - y2) > 1e-4:
            tracks.append(Track(round(x1, 3), round(y1, 3), round(x2, 3), round(y2, 3), w, layer, net))

    for c in comps:
        for p in c.pads:
            wx, wy, ww, wh = c.world_pad(p)
            if p.net == "GND" and p.kind == "smd":
                if c.ref == "U1" and p.num == "29":
                    continue
                if c.ref == "U1":
                    vx = wx - 1.5 if p.x < 0 else wx + 1.5
                    add_seg(wx, wy, vx, wy, TRACE_PWR, "F.Cu", "GND")
                    vias.append(Via(round(vx, 3), round(wy, 3), "GND"))
                elif c.ref == "U2":
                    vx = wx - 1.5 if p.x < -3 else (wx + 1.5 if p.x > 3 else wx)
                    vy = wy + 1.5 if p.y > 3 else (wy - 1.5 if p.y < -3 else wy)
                    add_seg(wx, wy, vx, vy, TRACE_SIG, "F.Cu", "GND")
                    vias.append(Via(round(vx, 3), round(wy, 3), "GND"))
                else:
                    vias.append(Via(round(wx, 3), round(wy, 3), "GND"))
                continue

            if not p.net or p.net == "GND":
                continue

            if c.ref == "U2":
                # Fanout outward by 1.25 mm on F.Cu
                fx, fy = wx, wy
                if p.x < -3:
                    fx = wx - 1.25
                elif p.x > 3:
                    fx = wx + 1.25
                elif p.y < -3:
                    fy = wy - 1.25
                elif p.y > 3:
                    fy = wy + 1.25
                gx = int(round(fx / GRID))
                gy = int(round(fy / GRID))
                add_seg(wx, wy, gx * GRID, gy * GRID, TRACE_SIG, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)
            elif c.ref == "J1" and p.kind == "smd":
                # Fanout upward from USB-C signal pads
                fy = wy - 1.5
                gx = int(round(wx / GRID))
                gy = int(round(fy / GRID))
                add_seg(wx, wy, gx * GRID, gy * GRID, TRACE_SIG, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)
            else:
                gx = int(round(wx / GRID))
                gy = int(round(wy / GRID))
                if abs(wx - gx * GRID) > 0.02 or abs(wy - gy * GRID) > 0.02:
                    add_seg(wx, wy, gx * GRID, gy * GRID, TRACE_SIG, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)

    # U1 central thermal vias
    for vx, vy in [(14.5, 14.5), (16.5, 14.5), (14.5, 16.5), (16.5, 16.5)]:
        vias.append(Via(vx, vy, "GND"))

    # 2. Build occupancy grids: owner[layer][y][x] = net_name or "__BLOCK__"
    owner: List[List[List[Optional[str]]]] = [
        [[None] * GW for _ in range(GH)],
        [[None] * GW for _ in range(GH)],
    ]

    # Mark board margin (0.75 mm keepout from edges)
    for y in range(GH):
        for x in range(GW):
            if x < 3 or x >= GW - 3 or y < 3 or y >= GH - 3:
                owner[0][y][x] = "__BLOCK__"
                owner[1][y][x] = "__BLOCK__"

    # Mark component pads + 0.18 mm clearance
    for c in comps:
        for p in c.pads:
            wx, wy, ww, wh = c.world_pad(p)
            pad_net = p.net if p.net else "__BLOCK__"
            clr = 0.18
            x0 = max(0, int(math.floor((wx - ww / 2 - clr) / GRID)))
            x1 = min(GW - 1, int(math.ceil((wx + ww / 2 + clr) / GRID)))
            y0 = max(0, int(math.floor((wy - wh / 2 - clr) / GRID)))
            y1 = min(GH - 1, int(math.ceil((wy + wh / 2 + clr) / GRID)))
            for l_name in ("F.Cu", "B.Cu"):
                if l_name in p.layers:
                    li = 0 if l_name == "F.Cu" else 1
                    for gy in range(y0, y1 + 1):
                        for gx in range(x0, x1 + 1):
                            if owner[li][gy][gx] is None or pad_net == "__BLOCK__":
                                owner[li][gy][gx] = pad_net

    # Mark GND vias on both layers
    for v in vias:
        gx, gy = int(round(v.x / GRID)), int(round(v.y / GRID))
        for dy in range(-1, 2):
            for dx in range(-1, 2):
                if 0 <= gx + dx < GW and 0 <= gy + dy < GH:
                    for li in (0, 1):
                        if owner[li][gy + dy][gx + dx] is None:
                            owner[li][gy + dy][gx + dx] = "GND"

    # Mark fanout stubs in owner
    for t in tracks:
        li = 0 if t.layer == "F.Cu" else 1
        steps = max(1, int(math.ceil(math.hypot(t.x2 - t.x1, t.y2 - t.y1) / (GRID * 0.5))))
        for s in range(steps + 1):
            u = s / steps
            gx = int(round((t.x1 + u * (t.x2 - t.x1)) / GRID))
            gy = int(round((t.y1 + u * (t.y2 - t.y1)) / GRID))
            if 0 <= gx < GW and 0 <= gy < GH:
                owner[li][gy][gx] = t.net

    # Group net terminals
    nets: Dict[str, List[Tuple[int, int, int]]] = {}
    for (ref, pnum), pt in entry_pts.items():
        for c in comps:
            if c.ref == ref:
                for p in c.pads:
                    if p.num == pnum:
                        nets.setdefault(p.net, []).append(pt)
                        break

    def net_sort_key(item):
        n, pts = item
        xs = [p[1] for p in pts]
        ys = [p[2] for p in pts]
        span = (max(xs) - min(xs)) + (max(ys) - min(ys))
        is_pwr = 1 if n in ("+3V3", "+5V", "VBUS_HOST") else 0
        return (is_pwr, len(pts), span)

    def can_step(li: int, x: int, y: int, net: str) -> bool:
        if not (3 <= x < GW - 3 and 3 <= y < GH - 3):
            return False
        o = owner[li][y][x]
        return o is None or o == net or o == f"__H_{net}__"

    def can_via(x: int, y: int, net: str) -> bool:
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                if not (3 <= x + dx < GW - 3 and 3 <= y + dy < GH - 3):
                    return False
                for li in (0, 1):
                    o = owner[li][y + dy][x + dx]
                    if o is not None and o != net and o != f"__H_{net}__":
                        return False
        return True

    def astar(starts: Set[Tuple[int, int, int]], goals: Set[Tuple[int, int, int]], net: str) -> Optional[List[Tuple[int, int, int]]]:
        pq = []
        dist: Dict[Tuple[int, int, int], float] = {}
        prev: Dict[Tuple[int, int, int], Optional[Tuple[int, int, int]]] = {}
        goal_list = list(goals)

        def h(l, x, y):
            return min(abs(x - gx) + abs(y - gy) for _, gx, gy in goal_list)

        for s in starts:
            dist[s] = 0.0
            prev[s] = None
            heapq.heappush(pq, (h(*s), 0.0, s))

        while pq:
            _, d, cur = heapq.heappop(pq)
            if cur in goals:
                path = []
                while cur is not None:
                    path.append(cur)
                    cur = prev[cur]
                return path[::-1]
            if d > dist.get(cur, 1e18):
                continue
            l, x, y = cur
            # 4-connected moves (orthogonal, clean DRC)
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nx, ny = x + dx, y + dy
                nxt = (l, nx, ny)
                if nxt not in goals and not can_step(l, nx, ny, net):
                    continue
                # Slight preference: F.Cu horizontal, B.Cu vertical
                step_cost = 1.0 if ((l == 0 and dy == 0) or (l == 1 and dx == 0)) else 1.15
                nd = d + step_cost
                if nd < dist.get(nxt, 1e18):
                    dist[nxt] = nd
                    prev[nxt] = cur
                    heapq.heappush(pq, (nd + h(l, nx, ny), nd, nxt))
            # Via to other layer
            nl = 1 - l
            nxt = (nl, x, y)
            if nxt in goals or can_via(x, y, net):
                nd = d + 6.0
                if nd < dist.get(nxt, 1e18):
                    dist[nxt] = nd
                    prev[nxt] = cur
                    heapq.heappush(pq, (nd + h(nl, x, y), nd, nxt))
        return None

    for net, pts in sorted(nets.items(), key=net_sort_key):
        # Deduplicate points
        unique_pts = list(dict.fromkeys(pts))
        if len(unique_pts) < 2:
            continue
        w = TRACE_PWR if net in ("+3V3", "+5V", "VBUS_HOST") else (TRACE_USB if "DN" in net or "DP" in net else TRACE_SIG)

        connected: Set[Tuple[int, int, int]] = {unique_pts[0]}
        remaining = set(unique_pts[1:])

        while remaining:
            path = astar(connected, remaining, net)
            if path is None:
                print(f"[ROUTER WARN] Could not route net {net} ({len(remaining)} terminals left)")
                break
            # Add path segments (merge collinear)
            for idx in range(len(path)):
                l, x, y = path[idx]
                owner[l][y][x] = net
                for dy in (-1, 0, 1):
                    for dx in (-1, 0, 1):
                        if 0 <= x + dx < GW and 0 <= y + dy < GH and owner[l][y + dy][x + dx] is None:
                            owner[l][y + dy][x + dx] = f"__H_{net}__"
                connected.add((l, x, y))
                if idx > 0:
                    pl, px, py = path[idx - 1]
                    if pl != l:
                        vias.append(Via(round(x * GRID, 3), round(y * GRID, 3), net))
                        for dy in (-1, 0, 1):
                            for dx in (-1, 0, 1):
                                if owner[0][y + dy][x + dx] is None:
                                    owner[0][y + dy][x + dx] = net
                                if owner[1][y + dy][x + dx] is None:
                                    owner[1][y + dy][x + dx] = net
                    else:
                        layer_name = "F.Cu" if l == 0 else "B.Cu"
                        if tracks and tracks[-1].net == net and tracks[-1].layer == layer_name:
                            lt = tracks[-1]
                            if (abs(lt.x2 - px * GRID) < 1e-4 and abs(lt.y2 - py * GRID) < 1e-4 and
                                ((abs(lt.x1 - lt.x2) < 1e-4 and abs(px - x) == 0) or
                                 (abs(lt.y1 - lt.y2) < 1e-4 and abs(py - y) == 0))):
                                lt.x2 = round(x * GRID, 3)
                                lt.y2 = round(y * GRID, 3)
                                continue
                        add_seg(px * GRID, py * GRID, x * GRID, y * GRID, w, layer_name, net)
            remaining.discard(path[-1])

    return tracks, vias


# ---------------------------------------------------------------------------
# Gerber, Excellon, KiCad, BOM, CPL, STL Stencil, SVG Export
# ---------------------------------------------------------------------------

def board_outline_pts() -> List[Tuple[float, float]]:
    pts = []
    r = CORNER_R
    corners = [
        (BOARD_W - r, BOARD_H - r, 0, 90),
        (r, BOARD_H - r, 90, 180),
        (r, r, 180, 270),
        (BOARD_W - r, r, 270, 360),
    ]
    for cx, cy, a0, a1 in corners:
        for step in range(9):
            a = math.radians(a0 + (a1 - a0) * step / 8.0)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    pts.append(pts[0])
    return pts


def gbr_coord(v_mm: float) -> int:
    return int(round(v_mm * 1_000_000))


def write_gerber_copper(path: str, comps: List[Component], tracks: List[Track], vias: List[Via], layer: str):
    apertures: Dict[Tuple, int] = {}
    next_code = 10

    def get_ap(kind: str, *args) -> int:
        nonlocal next_code
        key = (kind, *[round(a, 4) for a in args])
        if key not in apertures:
            apertures[key] = next_code
            next_code += 1
        return apertures[key]

    cmds: List[str] = []
    if layer == "B.Cu":
        clr = 0.25
        cmds.append("G36*")
        m = 0.4
        cmds.append(f"X{gbr_coord(m)}Y{gbr_coord(m)}D02*")
        cmds.append(f"X{gbr_coord(BOARD_W-m)}Y{gbr_coord(m)}D01*")
        cmds.append(f"X{gbr_coord(BOARD_W-m)}Y{gbr_coord(BOARD_H-m)}D01*")
        cmds.append(f"X{gbr_coord(m)}Y{gbr_coord(BOARD_H-m)}D01*")
        cmds.append(f"X{gbr_coord(m)}Y{gbr_coord(m)}D01*")
        cmds.append("G37*")
        cmds.append("%LPC*%")
        for c in comps:
            for p in c.pads:
                if "B.Cu" in p.layers and p.net != "GND":
                    wx, wy, ww, wh = c.world_pad(p)
                    d = get_ap("C", ww + 2 * clr) if p.shape == "circle" else get_ap("R", ww + 2 * clr, wh + 2 * clr)
                    cmds.append(f"D{d}*")
                    cmds.append(f"X{gbr_coord(wx)}Y{gbr_coord(BOARD_H - wy)}D03*")
        dv = get_ap("C", VIA_OD + 2 * clr)
        cmds.append(f"D{dv}*")
        for v in vias:
            if v.net != "GND":
                cmds.append(f"X{gbr_coord(v.x)}Y{gbr_coord(BOARD_H - v.y)}D03*")
        for t in tracks:
            if t.layer == "B.Cu" and t.net != "GND":
                dt = get_ap("C", t.w + 2 * clr)
                cmds.append(f"D{dt}*")
                cmds.append(f"X{gbr_coord(t.x1)}Y{gbr_coord(BOARD_H - t.y1)}D02*")
                cmds.append(f"X{gbr_coord(t.x2)}Y{gbr_coord(BOARD_H - t.y2)}D01*")
        cmds.append("%LPD*%")

    for c in comps:
        for p in c.pads:
            if layer not in p.layers:
                continue
            wx, wy, ww, wh = c.world_pad(p)
            d = get_ap("C", ww) if p.shape == "circle" else get_ap("R", ww, wh)
            cmds.append(f"D{d}*")
            cmds.append(f"X{gbr_coord(wx)}Y{gbr_coord(BOARD_H - wy)}D03*")

    for v in vias:
        d = get_ap("C", v.od)
        cmds.append(f"D{d}*")
        cmds.append(f"X{gbr_coord(v.x)}Y{gbr_coord(BOARD_H - v.y)}D03*")

    for t in tracks:
        if t.layer != layer:
            continue
        d = get_ap("C", t.w)
        cmds.append(f"D{d}*")
        cmds.append(f"X{gbr_coord(t.x1)}Y{gbr_coord(BOARD_H - t.y1)}D02*")
        cmds.append(f"X{gbr_coord(t.x2)}Y{gbr_coord(BOARD_H - t.y2)}D01*")

    with open(path, "w") as f:
        f.write("G04 GSlicer USB-Host Bridge Gerber*\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\n")
        for key, code in apertures.items():
            if key[0] == "C":
                f.write(f"%ADD{code}C,{key[1]:.4f}*%\n")
            else:
                f.write(f"%ADD{code}R,{key[1]:.4f}X{key[2]:.4f}*%\n")
        for cmd in cmds:
            f.write(cmd + "\n")
        f.write("M02*\n")


def write_gerber_mask_or_paste(path: str, comps: List[Component], layer: str, expand: float = 0.0):
    apertures: Dict[Tuple, int] = {}
    next_code = 10

    def get_ap(kind: str, *args) -> int:
        nonlocal next_code
        key = (kind, *[round(a, 4) for a in args])
        if key not in apertures:
            apertures[key] = next_code
            next_code += 1
        return apertures[key]

    cmds: List[str] = []
    for c in comps:
        for p in c.pads:
            if layer not in p.layers:
                continue
            wx, wy, ww, wh = c.world_pad(p)
            adj = -2 * p.paste_shrink if layer == "F.Paste" else 2 * expand
            w, h = max(0.1, ww + adj), max(0.1, wh + adj)
            d = get_ap("C", w) if p.shape == "circle" else get_ap("R", w, h)
            cmds.append(f"D{d}*")
            cmds.append(f"X{gbr_coord(wx)}Y{gbr_coord(BOARD_H - wy)}D03*")

    with open(path, "w") as f:
        f.write("G04 GSlicer USB-Host Bridge Gerber*\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\n")
        for key, code in apertures.items():
            if key[0] == "C":
                f.write(f"%ADD{code}C,{key[1]:.4f}*%\n")
            else:
                f.write(f"%ADD{code}R,{key[1]:.4f}X{key[2]:.4f}*%\n")
        if layer == "B.Cu":
            # Solid GND pour inset 0.4 mm from board edges, cleared around non-GND features
            f.write("G36*\n")
            m = 0.4
            f.write(f"X{gbr_coord(m)}Y{gbr_coord(m)}D02*\n")
            f.write(f"X{gbr_coord(BOARD_W-m)}Y{gbr_coord(m)}D01*\n")
            f.write(f"X{gbr_coord(BOARD_W-m)}Y{gbr_coord(BOARD_H-m)}D01*\n")
            f.write(f"X{gbr_coord(m)}Y{gbr_coord(BOARD_H-m)}D01*\n")
            f.write(f"X{gbr_coord(m)}Y{gbr_coord(m)}D01*\nG37*\n")
            f.write("%LPC*%\n")
            clr = 0.25
            for c in comps:
                for p in c.pads:
                    if "B.Cu" in p.layers and p.net != "GND":
                        wx, wy, ww, wh = c.world_pad(p)
                        f.write(f"%ADD900C,{ww+2*clr:.4f}*%\nD900*\n" if p.shape == "circle"
                                else f"%ADD901R,{ww+2*clr:.4f}X{wh+2*clr:.4f}*%\nD901*\n")
                        f.write(f"X{gbr_coord(wx)}Y{gbr_coord(BOARD_H-wy)}D03*\n")
            f.write(f"%ADD902C,{VIA_OD+2*clr:.4f}*%\nD902*\n")
            for v in vias:
                if v.net != "GND":
                    f.write(f"X{gbr_coord(v.x)}Y{gbr_coord(BOARD_H-v.y)}D03*\n")
            for t in tracks:
                if t.layer == "B.Cu" and t.net != "GND":
                    f.write(f"%ADD903C,{t.w+2*clr:.4f}*%\nD903*\n")
                    f.write(f"X{gbr_coord(t.x1)}Y{gbr_coord(BOARD_H-t.y1)}D02*\n")
                    f.write(f"X{gbr_coord(t.x2)}Y{gbr_coord(BOARD_H-t.y2)}D01*\n")
            f.write("%LPD*%\n")
        for cmd in cmds:
            f.write(cmd + "\n")
        f.write("M02*\n")


def write_gerber_outline(path: str):
    pts = board_outline_pts()
    with open(path, "w") as f:
        f.write("G04 Edge_Cuts*\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\n%ADD10C,0.1500*%\nD10*\n")
        x0, y0 = pts[0]
        f.write(f"X{gbr_coord(x0)}Y{gbr_coord(BOARD_H - y0)}D02*\n")
        for x, y in pts[1:]:
            f.write(f"X{gbr_coord(x)}Y{gbr_coord(BOARD_H - y)}D01*\n")
        f.write("M02*\n")


def write_gerber_silk(path: str, comps: List[Component]):
    with open(path, "w") as f:
        f.write("G04 F_Silkscreen*\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\n%ADD10C,0.1500*%\nD10*\n")
        for c in comps:
            if c.body_w <= 0 or c.body_h <= 0:
                continue
            hw, hh = c.body_w / 2.0, c.body_h / 2.0
            if int(round(c.rot)) % 180 == 90:
                hw, hh = hh, hw
            corners = [
                (c.x - hw, BOARD_H - (c.y - hh)),
                (c.x + hw, BOARD_H - (c.y - hh)),
                (c.x + hw, BOARD_H - (c.y + hh)),
                (c.x - hw, BOARD_H - (c.y + hh)),
            ]
            f.write(f"X{gbr_coord(corners[0][0])}Y{gbr_coord(corners[0][1])}D02*\n")
            for cx, cy in corners[1:] + [corners[0]]:
                f.write(f"X{gbr_coord(cx)}Y{gbr_coord(cy)}D01*\n")
        f.write("M02*\n")


def write_excellon_drill(path: str, comps: List[Component], vias: List[Via]):
    tools: Dict[float, int] = {}
    holes: List[Tuple[int, float, float]] = []

    def tool_for(d: float) -> int:
        dr = round(d, 3)
        if dr not in tools:
            tools[dr] = len(tools) + 1
        return tools[dr]

    for v in vias:
        holes.append((tool_for(v.drill), v.x, BOARD_H - v.y))
    for c in comps:
        for p in c.pads:
            if p.kind == "thru_hole":
                wx, wy, _, _ = c.world_pad(p)
                holes.append((tool_for(p.drill), wx, BOARD_H - wy))

    with open(path, "w") as f:
        f.write("M48\nMETRIC,TZ\n")
        for d, t in sorted(tools.items(), key=lambda kv: kv[1]):
            f.write(f"T{t:02d}C{d:.3f}\n")
        f.write("%\n")
        cur_t = -1
        for t, x, y in sorted(holes, key=lambda h: h[0]):
            if t != cur_t:
                f.write(f"T{t:02d}\n")
                cur_t = t
            f.write(f"X{x:.3f}Y{y:.3f}\n")
        f.write("M30\n")


def write_stencil_stl(path: str, comps: List[Component]):
    tris = []

    def add_box(x0, y0, x1, y1, z0, z1):
        if x1 <= x0 or y1 <= y0 or z1 <= z0:
            return
        v000 = (x0, y0, z0); v100 = (x1, y0, z0); v110 = (x1, y1, z0); v010 = (x0, y1, z0)
        v001 = (x0, y0, z1); v101 = (x1, y0, z1); v111 = (x1, y1, z1); v011 = (x0, y1, z1)
        tris.extend([(v000, v010, v110), (v000, v110, v100)])
        tris.extend([(v001, v101, v111), (v001, v111, v011)])
        tris.extend([(v000, v100, v101), (v000, v101, v001)])
        tris.extend([(v010, v011, v111), (v010, v111, v110)])
        tris.extend([(v000, v001, v011), (v000, v011, v010)])
        tris.extend([(v100, v110, v111), (v100, v111, v101)])

    holes = []
    for c in comps:
        for p in c.pads:
            if "F.Paste" not in p.layers:
                continue
            wx, wy, ww, wh = c.world_pad(p)
            aw = max(0.18, ww - 2 * p.paste_shrink - 0.04)
            ah = max(0.18, wh - 2 * p.paste_shrink - 0.04)
            gy = BOARD_H - wy
            holes.append((wx - aw / 2.0, gy - ah / 2.0, wx + aw / 2.0, gy + ah / 2.0))

    xs = sorted({0.0, BOARD_W} | {h[0] for h in holes} | {h[2] for h in holes})
    ys = sorted({0.0, BOARD_H} | {h[1] for h in holes} | {h[3] for h in holes})

    for ix in range(len(xs) - 1):
        x0, x1 = xs[ix], xs[ix + 1]
        if x1 - x0 < 1e-4:
            continue
        cx = 0.5 * (x0 + x1)
        for iy in range(len(ys) - 1):
            y0, y1 = ys[iy], ys[iy + 1]
            if y1 - y0 < 1e-4:
                continue
            cy = 0.5 * (y0 + y1)
            if any(hx0 < cx < hx1 and hy0 < cy < hy1 for hx0, hy0, hx1, hy1 in holes):
                continue
            add_box(x0, y0, x1, y1, 0.0, 0.15)

    gap, rim = 0.15, 4.0
    add_box(-rim, -rim, BOARD_W + rim, -gap, 0.0, 1.75)
    add_box(-rim, BOARD_H + gap, BOARD_W + rim, BOARD_H + rim, 0.0, 1.75)
    add_box(-rim, -gap, -gap, BOARD_H + gap, 0.0, 1.75)
    add_box(BOARD_W + gap, -gap, BOARD_W + rim, BOARD_H + gap, 0.0, 1.75)
    add_box(-gap, 0.0, 0.0, BOARD_H, 0.0, 0.15)
    add_box(BOARD_W, 0.0, BOARD_W + gap, BOARD_H, 0.0, 0.15)
    add_box(-gap, -gap, BOARD_W + gap, 0.0, 0.0, 0.15)
    add_box(-gap, BOARD_H, BOARD_W + gap, BOARD_H + gap, 0.0, 0.15)

    with open(path, "wb") as f:
        f.write(b"GSlicer USB-Host Bridge Solder Paste Stencil (0.15mm)".ljust(80, b"\0"))
        f.write(struct.pack("<I", len(tris)))
        for v1, v2, v3 in tris:
            ux, uy, uz = v2[0] - v1[0], v2[1] - v1[1], v2[2] - v1[2]
            vx, vy, vz = v3[0] - v1[0], v3[1] - v1[1], v3[2] - v1[2]
            nx, ny, nz = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
            ln = math.sqrt(nx * nx + ny * ny + nz * nz) or 1.0
            f.write(struct.pack("<12fH", nx / ln, ny / ln, nz / ln,
                                v1[0], v1[1], v1[2], v2[0], v2[1], v2[2], v3[0], v3[1], v3[2], 0))


def write_kicad_pcb(path: str, comps: List[Component], tracks: List[Track], vias: List[Via]):
    nets = sorted({p.net for c in comps for p in c.pads if p.net} | {t.net for t in tracks})
    net_ids = {"": 0}
    for i, n in enumerate(nets, 1):
        net_ids[n] = i

    with open(path, "w") as f:
        f.write('(kicad_pcb (version 20240108) (generator "gslicer-gen")\n')
        f.write('  (general (thickness 1.6))\n  (paper "A4")\n')
        f.write('  (layers\n    (0 "F.Cu" signal)\n    (31 "B.Cu" signal)\n'
                '    (36 "B.SilkS" user "B.Silkscreen")\n    (37 "F.SilkS" user "F.Silkscreen")\n'
                '    (38 "B.Mask" user)\n    (39 "F.Mask" user)\n    (44 "Edge.Cuts" user)\n  )\n')
        for n, nid in net_ids.items():
            f.write(f'  (net {nid} "{n}")\n')
        for c in comps:
            f.write(f'  (footprint "{c.footprint}" (layer "F.Cu") (at {c.x:.3f} {c.y:.3f} {c.rot:.1f})\n')
            f.write(f'    (property "Reference" "{c.ref}" (at 0 -2) (layer "F.SilkS") (uuid "{uid()}"))\n')
            f.write(f'    (property "Value" "{c.value}" (at 0 2) (layer "F.Fab") (uuid "{uid()}"))\n')
            for p in c.pads:
                nid = net_ids.get(p.net, 0)
                layers_str = " ".join(f'"{l}"' for l in p.layers)
                drill_str = f' (drill {p.drill:.3f})' if p.drill > 0 else ""
                f.write(f'    (pad "{p.num}" {p.kind} {p.shape} (at {p.x:.3f} {p.y:.3f}) '
                        f'(size {p.w:.3f} {p.h:.3f}){drill_str} (layers {layers_str}) '
                        f'(net {nid} "{p.net}") (uuid "{uid()}"))\n')
            f.write('  )\n')
        for t in tracks:
            f.write(f'  (segment (start {t.x1:.3f} {t.y1:.3f}) (end {t.x2:.3f} {t.y2:.3f}) '
                    f'(width {t.w:.3f}) (layer "{t.layer}") (net {net_ids[t.net]}) (uuid "{uid()}"))\n')
        for v in vias:
            f.write(f'  (via (at {v.x:.3f} {v.y:.3f}) (size {v.od:.3f}) (drill {v.drill:.3f}) '
                    f'(layers "F.Cu" "B.Cu") (net {net_ids[v.net]}) (uuid "{uid()}"))\n')
        # B.Cu GND zone
        pts = board_outline_pts()
        f.write(f'  (zone (net {net_ids["GND"]}) (net_name "GND") (layer "B.Cu") (uuid "{uid()}")\n')
        f.write('    (connect_pads (clearance 0.25))\n    (min_thickness 0.2)\n'
                '    (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.4))\n    (polygon (pts\n')
        for x, y in pts[:-1]:
            f.write(f'      (xy {x:.3f} {y:.3f})\n')
        f.write('    ))\n  )\n')
        for (x1, y1), (x2, y2) in zip(pts, pts[1:]):
            f.write(f'  (gr_line (start {x1:.3f} {y1:.3f}) (end {x2:.3f} {y2:.3f}) '
                    f'(stroke (width 0.15) (type solid)) (layer "Edge.Cuts") (uuid "{uid()}"))\n')
        f.write(')\n')


def write_kicad_sch(path: str, comps: List[Component]):
    with open(path, "w") as f:
        f.write(f'(kicad_sch (version 20231120) (generator "gslicer-gen") (uuid "{uid()}")\n')
        f.write('  (paper "A3")\n  (lib_symbols)\n')
        col_x, cur_y = 30.0, 30.0
        for c in comps:
            if c.ref.startswith("H"):
                continue
            h = max(10.0, len(c.pads) * 2.54 + 5.0)
            if cur_y + h > 270.0:
                col_x += 95.0
                cur_y = 30.0
            f.write(f'  (text "{c.ref}: {c.value}" (at {col_x:.2f} {cur_y:.2f} 0) '
                    f'(effects (font (size 1.5 1.5) bold)) (uuid "{uid()}"))\n')
            py = cur_y + 3.5
            for p in c.pads:
                if p.net:
                    f.write(f'  (label "{p.num}:{p.net}" (at {col_x + 4:.2f} {py:.2f} 0) '
                            f'(effects (font (size 1.0 1.0))) (uuid "{uid()}"))\n')
                    py += 2.54
            cur_y = py + 5.0
        f.write(')\n')


def write_bom_cpl(comps: List[Component]):
    groups: Dict[Tuple[str, str, str, str], List[str]] = {}
    for c in comps:
        if c.ref.startswith("H"):
            continue
        groups.setdefault((c.value, c.footprint, c.lcsc, c.desc), []).append(c.ref)
    with open(os.path.join(BASE_DIR, "fabrication", "bom.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Designator", "Qty", "Value", "Footprint", "LCSC", "Description"])
        for (val, fp, lcsc, desc), refs in groups.items():
            w.writerow([",".join(refs), len(refs), val, fp, lcsc, desc])
    with open(os.path.join(BASE_DIR, "fabrication", "cpl.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Designator", "Mid X", "Mid Y", "Rotation", "Layer"])
        for c in comps:
            if c.ref.startswith("H") or not c.smd_only:
                continue
            w.writerow([c.ref, f"{c.x:.3f}mm", f"{BOARD_H - c.y:.3f}mm", f"{c.rot:.1f}", "top"])


def write_svg_preview(path: str, comps: List[Component], tracks: List[Track], vias: List[Via], mode: str):
    scale = 12.0
    w_px, h_px = int((BOARD_W + 10) * scale), int((BOARD_H + 10) * scale)
    ox, oy = 5.0, 5.0
    lines = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{w_px}" height="{h_px}" viewBox="0 0 {BOARD_W+10} {BOARD_H+10}">']
    bg = "#0d1b12" if mode != "stencil" else "#ffffff"
    lines.append(f'<rect x="0" y="0" width="{BOARD_W+10}" height="{BOARD_H+10}" fill="{bg}"/>')
    pts = " ".join(f"{ox+x:.2f},{oy+y:.2f}" for x, y in board_outline_pts())
    board_fill = "#133a22" if mode != "stencil" else "#b0b8c0"
    lines.append(f'<polygon points="{pts}" fill="{board_fill}" stroke="#e5c158" stroke-width="0.25"/>')

    if mode in ("top", "bottom"):
        target_layer = "F.Cu" if mode == "top" else "B.Cu"
        color = "#d4af37" if mode == "top" else "#4aa3df"
        for t in tracks:
            if t.layer == target_layer:
                lines.append(f'<line x1="{ox+t.x1:.2f}" y1="{oy+t.y1:.2f}" x2="{ox+t.x2:.2f}" y2="{oy+t.y2:.2f}" '
                             f'stroke="{color}" stroke-width="{t.w:.2f}" stroke-linecap="round"/>')
        for c in comps:
            for p in c.pads:
                if target_layer not in p.layers:
                    continue
                wx, wy, ww, wh = c.world_pad(p)
                if p.shape == "circle":
                    lines.append(f'<circle cx="{ox+wx:.2f}" cy="{oy+wy:.2f}" r="{ww/2:.2f}" fill="{color}"/>')
                else:
                    lines.append(f'<rect x="{ox+wx-ww/2:.2f}" y="{oy+wy-wh/2:.2f}" width="{ww:.2f}" height="{wh:.2f}" fill="{color}"/>')
                if p.drill > 0:
                    lines.append(f'<circle cx="{ox+wx:.2f}" cy="{oy+wy:.2f}" r="{p.drill/2:.2f}" fill="{bg}"/>')
        for v in vias:
            lines.append(f'<circle cx="{ox+v.x:.2f}" cy="{oy+v.y:.2f}" r="{v.od/2:.2f}" fill="#c0c0c0"/>')
            lines.append(f'<circle cx="{ox+v.x:.2f}" cy="{oy+v.y:.2f}" r="{v.drill/2:.2f}" fill="{bg}"/>')
        if mode == "top":
            for c in comps:
                if c.body_w > 0:
                    bw, bh = (c.body_h, c.body_w) if int(round(c.rot)) % 180 == 90 else (c.body_w, c.body_h)
                    lines.append(f'<rect x="{ox+c.x-bw/2:.2f}" y="{oy+c.y-bh/2:.2f}" width="{bw:.2f}" height="{bh:.2f}" '
                                 f'fill="none" stroke="#ffffff" stroke-width="0.12" opacity="0.65"/>')
                    lines.append(f'<text x="{ox+c.x:.2f}" y="{oy+c.y:.2f}" fill="#ffffff" font-size="1.4" '
                                 f'text-anchor="middle" dominant-baseline="middle" font-family="monospace">{c.ref}</text>')
    elif mode == "stencil":
        for c in comps:
            for p in c.pads:
                if "F.Paste" not in p.layers:
                    continue
                wx, wy, ww, wh = c.world_pad(p)
                aw = max(0.18, ww - 2 * p.paste_shrink - 0.04)
                ah = max(0.18, wh - 2 * p.paste_shrink - 0.04)
                lines.append(f'<rect x="{ox+wx-aw/2:.2f}" y="{oy+wy-ah/2:.2f}" width="{aw:.2f}" height="{ah:.2f}" fill="#1a1a1a"/>')

    lines.append("</svg>")
    with open(path, "w") as f:
        f.write("\n".join(lines))


def run_drc_and_connectivity(comps: List[Component], tracks: List[Track], vias: List[Via]) -> Tuple[int, int, int]:
    parent: Dict[Tuple[str, float, float], Tuple[str, float, float]] = {}

    def find(a):
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    def union(a, b):
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[ra] = rb

    net_nodes: Dict[str, List[Tuple[str, float, float]]] = {}
    for c in comps:
        for p in c.pads:
            if not p.net or p.net == "GND":
                continue
            wx, wy, _, _ = c.world_pad(p)
            layers = [l for l in p.layers if l in ("F.Cu", "B.Cu")]
            for l in layers:
                node = (l, round(wx, 2), round(wy, 2))
                parent.setdefault(node, node)
                net_nodes.setdefault(p.net, []).append(node)
            if len(layers) == 2:
                union(("F.Cu", round(wx, 2), round(wy, 2)), ("B.Cu", round(wx, 2), round(wy, 2)))

    for v in vias:
        if v.net == "GND":
            continue
        n1, n2 = ("F.Cu", round(v.x, 2), round(v.y, 2)), ("B.Cu", round(v.x, 2), round(v.y, 2))
        parent.setdefault(n1, n1); parent.setdefault(n2, n2); union(n1, n2)

    for t in tracks:
        if t.net == "GND":
            continue
        n1, n2 = (t.layer, round(t.x1, 2), round(t.y1, 2)), (t.layer, round(t.x2, 2), round(t.y2, 2))
        parent.setdefault(n1, n1); parent.setdefault(n2, n2); union(n1, n2)

    all_nodes = list(parent.keys())
    for t in tracks:
        if t.net == "GND":
            continue
        n1 = (t.layer, round(t.x1, 2), round(t.y1, 2))
        dx, dy = t.x2 - t.x1, t.y2 - t.y1
        l2 = dx * dx + dy * dy
        if l2 > 1e-9:
            for node in all_nodes:
                if node[0] != t.layer:
                    continue
                proj = ((node[1] - t.x1) * dx + (node[2] - t.y1) * dy) / l2
                if -0.01 <= proj <= 1.01:
                    px, py = t.x1 + proj * dx, t.y1 + proj * dy
                    if math.hypot(node[1] - px, node[2] - py) <= 0.08:
                        union(n1, node)

    all_nodes = list(parent.keys())
    for i, a in enumerate(all_nodes):
        for b in all_nodes[i + 1:]:
            if a[0] == b[0] and math.hypot(a[1] - b[1], a[2] - b[2]) <= 0.08:
                union(a, b)

    unconnected = 0
    for net, nodes in net_nodes.items():
        roots = {find(n) for n in nodes}
        if len(roots) > 1:
            print(f"[CONN WARN] Net '{net}' has {len(roots)} disconnected islands: {roots}")
            unconnected += 1

    # Pad-to-pad DRC
    drc_errs = 0
    boxes = [(c.ref, p.num, p.net, *c.world_pad(p)) for c in comps for p in c.pads]
    for i, a in enumerate(boxes):
        for b in boxes[i + 1:]:
            if a[0] == b[0] or (a[2] and a[2] == b[2]):
                continue
            dx = abs(a[3] - b[3]) - (a[5] + b[5]) / 2.0
            dy = abs(a[4] - b[4]) - (a[6] + b[6]) / 2.0
            if max(dx, dy) < 0.15:
                print(f"[PAD DRC] {a[0]}.{a[1]} ({a[2]}) <-> {b[0]}.{b[1]} ({b[2]}): gap={max(dx,dy):.3f}mm")
                drc_errs += 1

    # Track-to-track crossing DRC
    def ccw(ax, ay, bx, by, cx, cy):
        return (cy - ay) * (bx - ax) > (by - ay) * (cx - ax)

    t2t = 0
    for i, a in enumerate(tracks):
        for b in tracks[i + 1:]:
            if a.layer == b.layer and a.net != b.net:
                if (ccw(a.x1, a.y1, b.x1, b.y1, b.x2, b.y2) != ccw(a.x2, a.y2, b.x1, b.y1, b.x2, b.y2) and
                        ccw(a.x1, a.y1, a.x2, a.y2, b.x1, b.y1) != ccw(a.x1, a.y1, a.x2, a.y2, b.x2, b.y2)):
                    print(f"[T2T CROSS] {a.layer}: {a.net} X {b.net}")
                    t2t += 1

    return unconnected, drc_errs, t2t


def main():
    comps = build_design()
    tracks, vias = route_board(comps)
    unconnected, drc_errs, t2t = run_drc_and_connectivity(comps, tracks, vias)
    print(f"Components: {len(comps)}, Tracks: {len(tracks)}, Vias: {len(vias)}")
    print(f"Connectivity issues: {unconnected}, Pad DRC errors: {drc_errs}, Track crossings: {t2t}")

    write_kicad_sch(os.path.join(BASE_DIR, "gslicer_usb_bridge.kicad_sch"), comps)
    write_kicad_pcb(os.path.join(BASE_DIR, "gslicer_usb_bridge.kicad_pcb"), comps, tracks, vias)
    write_gerber_copper(os.path.join(BASE_DIR, "gerbers", "F_Cu.gtl"), comps, tracks, vias, "F.Cu")
    write_gerber_copper(os.path.join(BASE_DIR, "gerbers", "B_Cu.gbl"), comps, tracks, vias, "B.Cu")
    write_gerber_mask_or_paste(os.path.join(BASE_DIR, "gerbers", "F_Mask.gts"), comps, "F.Mask", expand=0.05)
    write_gerber_mask_or_paste(os.path.join(BASE_DIR, "gerbers", "B_Mask.gbs"), comps, "B.Mask", expand=0.05)
    write_gerber_mask_or_paste(os.path.join(BASE_DIR, "gerbers", "F_Paste.gtp"), comps, "F.Paste", expand=0.0)
    write_gerber_silk(os.path.join(BASE_DIR, "gerbers", "F_Silkscreen.gto"), comps)
    write_gerber_outline(os.path.join(BASE_DIR, "gerbers", "Edge_Cuts.gm1"))
    write_excellon_drill(os.path.join(BASE_DIR, "gerbers", "drill.drl"), comps, vias)
    write_bom_cpl(comps)
    write_stencil_stl(os.path.join(BASE_DIR, "stencil", "stencil_top.stl"), comps)
    write_svg_preview(os.path.join(BASE_DIR, "previews", "pcb_top.svg"), comps, tracks, vias, "top")
    write_svg_preview(os.path.join(BASE_DIR, "previews", "pcb_bottom.svg"), comps, tracks, vias, "bottom")
    write_svg_preview(os.path.join(BASE_DIR, "previews", "stencil.svg"), comps, tracks, vias, "stencil")


if __name__ == "__main__":
    main()
