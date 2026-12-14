#!/usr/bin/env python3
"""Generate schematic, PCB, Gerbers, drill, BOM, CPL, STL stencil, and SVG previews
for the GSlicer USB-Host Bridge (ESP32-C6-WROOM-1U + CH32V203C8T6).
"""

import csv
import heapq
import math
import os
import struct
import sys
import uuid
from dataclasses import dataclass, field
from typing import Dict, Iterable, List, Optional, Set, Tuple

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
BOARD_W = 50.0
BOARD_H = 35.0
CORNER_R = 2.0

# Design rules (mm) — OSH Park 2-layer compatible (6 mil trace/space, 10 mil drill, 5 mil ring, 15 mil edge)
GRID = 0.25
GW = int(round(BOARD_W / GRID))
GH = int(round(BOARD_H / GRID))
TRACE_SIG = 0.18
TRACE_USB = 0.22
TRACE_PWR = 0.28
VIA_OD = 0.56
VIA_DRILL = 0.28
MIN_CLR = 0.1524
MIN_EDGE = 0.3810
MIN_DRILL_CLR = 0.2500
ROUTE_EDGE_KEEPOUT = 0.75
ROUTE_CLR = 0.17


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


def fp_0603() -> List[Pad]:
    return [Pad("1", -0.775, 0.0, 0.80, 0.95), Pad("2", 0.775, 0.0, 0.80, 0.95)]


def fp_0805() -> List[Pad]:
    return [Pad("1", -0.95, 0.0, 1.0, 1.3), Pad("2", 0.95, 0.0, 1.0, 1.3)]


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


def fp_kmr2() -> List[Pad]:
    """C&K KMR231GLFS 4.2x2.8 mm compact SMD tact switch (1-2 shorted, 3-4 shorted)."""
    return [
        Pad("1", -2.05, -0.8, 0.9, 0.9),
        Pad("2", 2.05, -0.8, 0.9, 0.9),
        Pad("3", -2.05, 0.8, 0.9, 0.9),
        Pad("4", 2.05, 0.8, 0.9, 0.9),
    ]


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
        Pad("SH1", -4.32, -1.80, 1.7, 2.1, shape="oval", kind="thru_hole", drill=1.0,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH2", 4.32, -1.80, 1.7, 2.1, shape="oval", kind="thru_hole", drill=1.0,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH3", -4.32, 1.80, 1.7, 2.1, shape="oval", kind="thru_hole", drill=1.0,
            layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask")),
        Pad("SH4", 4.32, 1.80, 1.7, 2.1, shape="oval", kind="thru_hole", drill=1.0,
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
    return [Pad("1", 0.0, 0.0, 4.4, 4.4, shape="circle", kind="thru_hole", drill=2.7,
                layers=("F.Cu", "B.Cu", "F.Mask", "B.Mask"))]


# ---------------------------------------------------------------------------
# Placement & Netlist (50.0 x 35.0 mm compacted single-side assembly)
# ---------------------------------------------------------------------------

def build_design() -> List[Component]:
    comps: List[Component] = []

    for idx, (mx, my) in enumerate([(2.75, 2.75), (47.25, 2.75), (2.75, 32.25), (47.25, 32.25)], 1):
        c = Component(f"H{idx}", "MountingHole_M2.5", "MountingHole_2.7mm_M2.5", mx, my, 0,
                      fp_mounting_hole(), 4.4, 4.4, smd_only=False, desc="M2.5 mounting hole")
        c.pads[0].net = "GND"
        comps.append(c)

    u1 = Component("U1", "ESP32-C6-WROOM-1U", "Espressif:ESP32-C6-WROOM-1U",
                   15.0, 11.25, 0.0, fp_esp32_c6_wroom_1u(), 18.0, 19.2,
                   lcsc="C5744943", desc="ESP32-C6 Wi-Fi 6 module w/ U.FL")
    # Inter-chip UART/control lines use right-side non-strapping GPIO19..23 facing U2
    # (instead of left-side strapping GPIO4/5), and GPIO23 -> CH32_BOOT0 enables UART ISP flashing.
    u1_nets = {
        "1": "GND", "2": "+3V3", "3": "ESP_EN", "10": "ESP_IO8",
        "13": "ESP_DN", "14": "ESP_DP", "15": "ESP_BOOT", "16": "ESP_LED",
        "17": "CH32_TX_R", "18": "CH32_RX_R", "19": "CH32_IRQ",
        "20": "CH32_NRST", "21": "CH32_BOOT0",
        "24": "ESP_RXD0", "25": "ESP_TXD0",
        "28": "GND", "29": "GND",
    }
    for p in u1.pads:
        p.net = u1_nets.get(p.num, "")
    comps.append(u1)

    # Rotated 270 deg so PB6/PB7 (USBFS_DM/DP) face East directly into R5/R6 -> U6 -> J2,
    # OSC_IN/OUT face North to Y1, and PA8..PA14 face South to U4/R12/R13/J4.
    u2 = Component("U2", "CH32V203C8T6", "Package_QFP:LQFP-48_7x7mm_P0.5mm",
                   33.0, 16.5, 270.0, fp_lqfp48(), 7.0, 7.0,
                   lcsc="C3001172", desc="CH32V203C8T6 RISC-V MCU w/ USBFS Host")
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

    u3 = Component("U3", "AP2112K-3.3", "Package_TO_SOT_SMD:SOT-23-5",
                   4.5, 26.5, 0.0, fp_sot23_5(), 2.9, 1.6,
                   lcsc="C51118", desc="3.3V 600mA ceramic-stable LDO")
    for p, n in zip(u3.pads, ["+5V", "GND", "+5V", "", "+3V3"]):
        p.net = n
    comps.append(u3)

    u4 = Component("U4", "SY6280AAC", "Package_TO_SOT_SMD:SOT-23-5",
                   41.5, 26.5, 0.0, fp_sot23_5(), 2.9, 1.6,
                   lcsc="C73292", desc="5V USB Host current-limit switch")
    # SY6280AAC SOT-23-5 pinout per its datasheet: 1 OUT, 2 GND, 3 ISET, 4 EN, 5 IN.
    # IN takes +5V and OUT feeds the printer port, so swapping them back-feeds VBUS.
    for p, n in zip(u4.pads, ["VBUS_HOST", "GND", "VBUS_ISET", "VBUS_EN", "+5V"]):
        p.net = n
    comps.append(u4)

    u5 = Component("U5", "USBLC6-2SC6", "Package_TO_SOT_SMD:SOT-23-6",
                   15.0, 24.75, 0.0, fp_sot23_6(), 2.9, 1.6,
                   lcsc="C7519", desc="USB ESD protection (USB-C)")
    for p, n in zip(u5.pads, ["USBC_DN", "GND", "USBC_DP", "USBC_DP", "+5V", "USBC_DN"]):
        p.net = n
    comps.append(u5)

    u6 = Component("U6", "USBLC6-2SC6", "Package_TO_SOT_SMD:SOT-23-6",
                   41.0, 16.5, 90.0, fp_sot23_6(), 2.9, 1.6,
                   lcsc="C7519", desc="USB ESD protection (USB-A Host)")
    for p, n in zip(u6.pads, ["USBA_DN", "GND", "USBA_DP", "USBA_DP", "VBUS_HOST", "USBA_DN"]):
        p.net = n
    comps.append(u6)

    y1 = Component("Y1", "8MHz", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
                   32.25, 6.75, 0.0, fp_xtal_3225(), 3.2, 2.5,
                   lcsc="C115962", desc="8 MHz ±20ppm crystal")
    for p, n in zip(y1.pads, ["OSC_IN", "GND", "OSC_OUT", "GND"]):
        p.net = n
    comps.append(y1)

    j1 = Component("J1", "USB_C_Receptacle_USB2.0", "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
                   15.0, 31.7, 0.0, fp_usbc_16p(), 9.0, 7.3, smd_only=False,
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
                   46.5, 16.5, 90.0, fp_usba_host(), 14.0, 10.0, smd_only=False,
                   lcsc="C2345", desc="USB-A Host port for 3D printer")
    j2_nets = {"1": "VBUS_HOST", "2": "USBA_DN", "3": "USBA_DP", "4": "GND", "SH1": "GND", "SH2": "GND"}
    for p in j2.pads:
        p.net = j2_nets[p.num]
    comps.append(j2)

    j5 = Component("J5", "ESP_UART0_3P", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
                   26.5, 32.25, 0.0, fp_pin_header(3), 7.62, 2.54, smd_only=False,
                   desc="ESP32-C6 UART0 (TXD0,RXD0,GND)")
    for p, n in zip(j5.pads, ["ESP_TXD0", "ESP_RXD0", "GND"]):
        p.net = n
    comps.append(j5)

    j4 = Component("J4", "CH32_SWD_4P", "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical",
                   38.0, 32.25, 0.0, fp_pin_header(4), 10.2, 2.54, smd_only=False,
                   desc="CH32V203 SWD (3V3,SWDIO,SWCLK,GND)")
    for p, n in zip(j4.pads, ["+3V3", "SWDIO", "SWCLK", "GND"]):
        p.net = n
    comps.append(j4)

    sw1 = Component("SW1", "SW_RST", "Button_Switch_SMD:SW_SPST_CK_KMR2",
                    2.5, 10.0, 90.0, fp_kmr2(), 4.2, 2.8,
                    lcsc="C2936222", desc="ESP32-C6 Reset (KMR231GLFS)")
    for p, n in zip(sw1.pads, ["ESP_EN", "ESP_EN", "GND", "GND"]):
        p.net = n
    comps.append(sw1)

    sw2 = Component("SW2", "SW_BOOT", "Button_Switch_SMD:SW_SPST_CK_KMR2",
                    2.5, 16.5, 90.0, fp_kmr2(), 4.2, 2.8,
                    lcsc="C2936222", desc="ESP32-C6 Boot (KMR231GLFS)")
    for p, n in zip(sw2.pads, ["ESP_BOOT", "ESP_BOOT", "GND", "GND"]):
        p.net = n
    comps.append(sw2)

    def add_passive(pkg: str, ref: str, val: str, x: float, y: float, rot: float, n1: str, n2: str, desc: str = ""):
        is_res = "R" in val or "k" in val
        if pkg == "0805":
            fp = "Resistor_SMD:R_0805_2012Metric" if is_res else "Capacitor_SMD:C_0805_2012Metric"
            c = Component(ref, val, fp, x, y, rot, fp_0805(), 2.0, 1.25, desc=desc)
        else:
            fp = "Resistor_SMD:R_0603_1608Metric" if is_res else "Capacitor_SMD:C_0603_1608Metric"
            c = Component(ref, val, fp, x, y, rot, fp_0603(), 1.6, 0.8, desc=desc)
        c.pads[0].net, c.pads[1].net = n1, n2
        comps.append(c)

    add_passive("0603", "R1", "5.1k", 9.0, 28.0, 90.0, "CC1", "GND", "USB-C CC1 5.1k")
    add_passive("0603", "R2", "5.1k", 21.0, 28.0, 90.0, "CC2", "GND", "USB-C CC2 5.1k")
    add_passive("0603", "R3", "22R", 9.5, 23.0, 0.0, "ESP_DN", "USBC_DN", "ESP32 USB D- 22R")
    add_passive("0603", "R4", "22R", 9.5, 25.0, 0.0, "ESP_DP", "USBC_DP", "ESP32 USB D+ 22R")
    add_passive("0603", "R5", "22R", 39.5, 20.5, 0.0, "HOST_DN", "USBA_DN", "USB Host D- 22R")
    add_passive("0603", "R6", "22R", 39.5, 12.5, 0.0, "HOST_DP", "USBA_DP", "USB Host D+ 22R")
    add_passive("0603", "R7", "10k", 3.5, 6.25, 0.0, "+3V3", "ESP_EN", "ESP32 EN pull-up")
    add_passive("0603", "R8", "10k", 25.5, 23.0, 0.0, "+3V3", "ESP_BOOT", "ESP32 IO9 pull-up")
    add_passive("0603", "R9", "10k", 3.5, 20.5, 0.0, "+3V3", "ESP_IO8", "ESP32 IO8 pull-up")
    add_passive("0603", "R12", "33R", 29.0, 24.5, 0.0, "CH32_TX_R", "CH32_TX", "UART TX 33R")
    add_passive("0603", "R13", "33R", 29.0, 26.5, 0.0, "CH32_RX_R", "CH32_RX", "UART RX 33R")
    add_passive("0603", "R14", "10k", 36.75, 8.75, 0.0, "+3V3", "CH32_NRST", "CH32 NRST pull-up")
    add_passive("0603", "R15", "10k", 41.25, 9.75, 0.0, "CH32_BOOT0", "GND", "CH32 BOOT0 pull-down")
    add_passive("0603", "R16", "10k", 26.25, 21.0, 0.0, "CH32_BOOT1", "GND", "CH32 BOOT1 pull-down")
    add_passive("0603", "R17", "10k", 36.5, 26.0, 0.0, "VBUS_EN", "GND", "VBUS_EN pull-down")
    add_passive("0603", "R18", "6.8k", 45.25, 26.5, 90.0, "VBUS_ISET", "GND", "SY6280 ~1A limit")
    add_passive("0603", "R19", "1k", 24.5, 28.5, 0.0, "+3V3", "LED_PWR_A", "PWR LED 1k")
    add_passive("0603", "R20", "1k", 29.0, 28.5, 0.0, "ESP_LED", "LED_STS_A", "Status LED 1k")

    d1 = Component("D1", "LED_RED", "LED_SMD:LED_0603_1608Metric", 21.0, 24.5, 0.0, fp_0603(), 1.6, 0.8, desc="Power LED")
    d1.pads[0].net, d1.pads[1].net = "LED_PWR_A", "GND"
    comps.append(d1)
    d2 = Component("D2", "LED_GRN", "LED_SMD:LED_0603_1608Metric", 21.0, 22.75, 0.0, fp_0603(), 1.6, 0.8, desc="Status LED")
    d2.pads[0].net, d2.pads[1].net = "LED_STS_A", "GND"
    comps.append(d2)

    add_passive("0805", "C1", "10uF", 7.0, 31.25, 90.0, "+5V", "GND", "LDO input 10uF")
    add_passive("0805", "C2", "22uF", 7.0, 27.0, 90.0, "+3V3", "GND", "LDO output 22uF")
    add_passive("0805", "C3", "10uF", 28.5, 2.25, 0.0, "+3V3", "GND", "ESP32 3V3 10uF")
    add_passive("0603", "C4", "100nF", 28.5, 4.25, 0.0, "+3V3", "GND", "ESP32 3V3 100nF")
    add_passive("0603", "C5", "1uF", 5.5, 22.5, 0.0, "ESP_EN", "GND", "ESP32 EN 1uF")
    add_passive("0603", "C6", "100nF", 26.25, 11.25, 0.0, "+3V3", "GND", "CH32 VDD1 100nF")
    add_passive("0603", "C7", "100nF", 33.5, 24.5, 90.0, "+3V3", "GND", "CH32 VDD2 100nF")
    add_passive("0603", "C8", "100nF", 37.5, 6.25, 0.0, "+3V3", "GND", "CH32 VDDA 100nF")
    add_passive("0603", "C9", "18pF", 28.5, 6.75, 90.0, "OSC_IN", "GND", "8MHz XTAL C1")
    add_passive("0603", "C10", "18pF", 35.0, 3.75, 0.0, "OSC_OUT", "GND", "8MHz XTAL C2")
    add_passive("0603", "C11", "100nF", 39.25, 3.5, 0.0, "CH32_NRST", "GND", "CH32 NRST 100nF")
    add_passive("0805", "C12", "22uF", 41.5, 22.75, 0.0, "VBUS_HOST", "GND", "USB Host VBUS 22uF")

    return comps


# ---------------------------------------------------------------------------
# Shared Exact 2D Geometry Helpers (used by Router and DRC)
# ---------------------------------------------------------------------------

def dist_pt_seg(px: float, py: float, x1: float, y1: float, x2: float, y2: float) -> float:
    dx, dy = x2 - x1, y2 - y1
    l2 = dx * dx + dy * dy
    if l2 <= 1e-12:
        return math.hypot(px - x1, py - y1)
    u = max(0.0, min(1.0, ((px - x1) * dx + (py - y1) * dy) / l2))
    return math.hypot(px - (x1 + u * dx), py - (y1 + u * dy))


def dist_pt_pad(px: float, py: float, wx: float, wy: float, ww: float, wh: float, shape: str) -> float:
    if shape == "circle":
        return max(0.0, math.hypot(px - wx, py - wy) - ww / 2.0)
    if shape == "oval":
        r = min(ww, wh) / 2.0
        if ww >= wh:
            half_seg = (ww - wh) / 2.0
            return max(0.0, dist_pt_seg(px, py, wx - half_seg, wy, wx + half_seg, wy) - r)
        half_seg = (wh - ww) / 2.0
        return max(0.0, dist_pt_seg(px, py, wx, wy - half_seg, wx, wy + half_seg) - r)
    dx = max(0.0, abs(px - wx) - ww / 2.0)
    dy = max(0.0, abs(py - wy) - wh / 2.0)
    return math.hypot(dx, dy)


def _ccw(ax: float, ay: float, bx: float, by: float, cx: float, cy: float) -> float:
    return (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)


def _on_seg(ax: float, ay: float, bx: float, by: float, cx: float, cy: float) -> bool:
    return (min(ax, bx) - 1e-9 <= cx <= max(ax, bx) + 1e-9 and
            min(ay, by) - 1e-9 <= cy <= max(ay, by) + 1e-9)


def dist_seg_seg(ax1: float, ay1: float, ax2: float, ay2: float,
                 bx1: float, by1: float, bx2: float, by2: float) -> float:
    d1 = _ccw(bx1, by1, bx2, by2, ax1, ay1)
    d2 = _ccw(bx1, by1, bx2, by2, ax2, ay2)
    d3 = _ccw(ax1, ay1, ax2, ay2, bx1, by1)
    d4 = _ccw(ax1, ay1, ax2, ay2, bx2, by2)
    if ((d1 > 0 and d2 < 0) or (d1 < 0 and d2 > 0)) and ((d3 > 0 and d4 < 0) or (d3 < 0 and d4 > 0)):
        return 0.0
    if abs(d1) < 1e-9 and _on_seg(bx1, by1, bx2, by2, ax1, ay1):
        return 0.0
    if abs(d2) < 1e-9 and _on_seg(bx1, by1, bx2, by2, ax2, ay2):
        return 0.0
    if abs(d3) < 1e-9 and _on_seg(ax1, ay1, ax2, ay2, bx1, by1):
        return 0.0
    if abs(d4) < 1e-9 and _on_seg(ax1, ay1, ax2, ay2, bx2, by2):
        return 0.0
    return min(
        dist_pt_seg(ax1, ay1, bx1, by1, bx2, by2),
        dist_pt_seg(ax2, ay2, bx1, by1, bx2, by2),
        dist_pt_seg(bx1, by1, ax1, ay1, ax2, ay2),
        dist_pt_seg(bx2, by2, ax1, ay1, ax2, ay2),
    )


def dist_seg_pad(x1: float, y1: float, x2: float, y2: float,
                 wx: float, wy: float, ww: float, wh: float, shape: str) -> float:
    if shape == "circle":
        return max(0.0, dist_pt_seg(wx, wy, x1, y1, x2, y2) - ww / 2.0)
    if shape == "oval":
        r = min(ww, wh) / 2.0
        if ww >= wh:
            h = (ww - wh) / 2.0
            return max(0.0, dist_seg_seg(x1, y1, x2, y2, wx - h, wy, wx + h, wy) - r)
        h = (wh - ww) / 2.0
        return max(0.0, dist_seg_seg(x1, y1, x2, y2, wx, wy - h, wx, wy + h) - r)
    rx0, ry0, rx1, ry1 = wx - ww / 2.0, wy - wh / 2.0, wx + ww / 2.0, wy + wh / 2.0
    if (rx0 <= x1 <= rx1 and ry0 <= y1 <= ry1) or (rx0 <= x2 <= rx1 and ry0 <= y2 <= ry1):
        return 0.0
    edges = [
        (rx0, ry0, rx1, ry0),
        (rx1, ry0, rx1, ry1),
        (rx1, ry1, rx0, ry1),
        (rx0, ry1, rx0, ry0),
    ]
    return min(dist_seg_seg(x1, y1, x2, y2, ex1, ey1, ex2, ey2) for ex1, ey1, ex2, ey2 in edges)


def dist_pad_pad(a: Tuple[float, float, float, float, str],
                 b: Tuple[float, float, float, float, str]) -> float:
    awx, awy, aww, awh, ash = a
    bwx, bwy, bww, bwh, bsh = b
    if ash == "rect" and bsh == "rect":
        dx = max(0.0, abs(awx - bwx) - (aww + bww) / 2.0)
        dy = max(0.0, abs(awy - bwy) - (awh + bwh) / 2.0)
        return math.hypot(dx, dy)
    if ash == "circle" and bsh == "circle":
        return max(0.0, math.hypot(awx - bwx, awy - bwy) - (aww + bww) / 2.0)
    if ash == "circle":
        return max(0.0, dist_pt_pad(awx, awy, bwx, bwy, bww, bwh, bsh) - aww / 2.0)
    if bsh == "circle":
        return max(0.0, dist_pt_pad(bwx, bwy, awx, awy, aww, awh, ash) - bww / 2.0)
    # oval vs rect or oval vs oval
    if ash == "oval":
        r = min(aww, awh) / 2.0
        if aww >= awh:
            h = (aww - awh) / 2.0
            return max(0.0, dist_seg_pad(awx - h, awy, awx + h, awy, bwx, bwy, bww, bwh, bsh) - r)
        h = (awh - aww) / 2.0
        return max(0.0, dist_seg_pad(awx, awy - h, awx, awy + h, bwx, bwy, bww, bwh, bsh) - r)
    r = min(bww, bwh) / 2.0
    if bww >= bwh:
        h = (bww - bwh) / 2.0
        return max(0.0, dist_seg_pad(bwx - h, bwy, bwx + h, bwy, awx, awy, aww, awh, ash) - r)
    h = (bwh - bww) / 2.0
    return max(0.0, dist_seg_pad(bwx, bwy - h, bwx, bwy + h, awx, awy, aww, awh, ash) - r)


def pt_edge_clearance(x: float, y: float) -> float:
    """Signed distance inside the rounded-rectangle board outline (negative if outside)."""
    d = min(x, BOARD_W - x, y, BOARD_H - y)
    cx = CORNER_R if x < CORNER_R else (BOARD_W - CORNER_R if x > BOARD_W - CORNER_R else None)
    cy = CORNER_R if y < CORNER_R else (BOARD_H - CORNER_R if y > BOARD_H - CORNER_R else None)
    if cx is not None and cy is not None:
        d = min(d, CORNER_R - math.hypot(x - cx, y - cy))
    return d


# ---------------------------------------------------------------------------
# 2-Layer Turn-Penalized Grid A* Autorouter (0.25 mm grid, exact clearance sets)
# ---------------------------------------------------------------------------

def route_board(comps: List[Component]) -> Tuple[List[Track], List[Via], int]:
    tracks: List[Track] = []
    vias: List[Via] = []
    comp_map = {c.ref: c for c in comps}
    pad_map = {(c.ref, p.num): (c, p) for c in comps for p in c.pads}

    def add_seg(x1: float, y1: float, x2: float, y2: float, w: float, layer: str, net: str):
        if abs(x1 - x2) > 1e-4 or abs(y1 - y2) > 1e-4:
            tracks.append(Track(round(x1, 3), round(y1, 3), round(x2, 3), round(y2, 3), w, layer, net))

    def snap_pt(x: float, y: float) -> Tuple[int, int]:
        return (
            max(3, min(GW - 4, int(round(x / GRID)))),
            max(3, min(GH - 4, int(round(y / GRID)))),
        )

    def net_w(net: str) -> float:
        if net in ("+3V3", "+5V", "VBUS_HOST"):
            return TRACE_PWR
        if "DN" in net or "DP" in net:
            return TRACE_USB
        return TRACE_SIG

    # 1. Pre-create planar bridges, fanouts, and GND thermal/return vias
    # Map (c.ref, p.num) -> (layer_idx 0=F, 1=B, gx, gy); exclude already bridged duplicate pads.
    entry_pts: Dict[Tuple[str, str], Tuple[int, int, int]] = {}
    bridged_skip: Set[Tuple[str, str]] = set()

    # U1 central thermal pad: stitch 3x3 copper sub-pads + 4 thermal vias
    u1_29_pts = [comp_map["U1"].world_pad(p) for p in comp_map["U1"].pads if p.num == "29"]
    xs_29 = sorted({round(wp[0], 3) for wp in u1_29_pts})
    ys_29 = sorted({round(wp[1], 3) for wp in u1_29_pts})
    for y29 in ys_29:
        add_seg(xs_29[0], y29, xs_29[-1], y29, TRACE_PWR, "F.Cu", "GND")
    for x29 in xs_29:
        add_seg(x29, ys_29[0], x29, ys_29[-1], TRACE_PWR, "F.Cu", "GND")
    for vx, vy in [(13.5, 8.75), (13.5, 10.0), (14.75, 8.75), (14.75, 10.0)]:
        vias.append(Via(vx, vy, "GND"))

    # SW1 & SW2 internal 1-2 signal jumpers on F.Cu
    for sw_ref in ("SW1", "SW2"):
        c1, p1 = pad_map[(sw_ref, "1")]
        _, p2 = pad_map[(sw_ref, "2")]
        x1, y1, _, _ = c1.world_pad(p1)
        x2, y2, _, _ = c1.world_pad(p2)
        add_seg(x1, y1, x2, y2, TRACE_SIG, "F.Cu", p1.net)
        bridged_skip.add((sw_ref, "2"))

    # J1 planar F.Cu USB-C horseshoe bridge (0 vias on USB-C D+/D-)
    j1 = comp_map["J1"]
    dn2_x, dn2_y, _, _ = j1.world_pad(pad_map[("J1", "DN2")][1])
    dn1_x, dn1_y, _, _ = j1.world_pad(pad_map[("J1", "DN1")][1])
    add_seg(dn2_x, dn2_y, dn2_x, 27.50, TRACE_SIG, "F.Cu", "USBC_DN")
    add_seg(dn2_x, 27.50, dn1_x, 27.50, TRACE_SIG, "F.Cu", "USBC_DN")
    add_seg(dn1_x, 27.50, dn1_x, dn1_y, TRACE_SIG, "F.Cu", "USBC_DN")
    gx_dn, gy_dn = snap_pt(dn2_x, 27.50)
    entry_pts[("J1", "DN2")] = (0, gx_dn, gy_dn)
    bridged_skip.add(("J1", "DN1"))

    dp1_x, dp1_y, _, _ = j1.world_pad(pad_map[("J1", "DP1")][1])
    dp2_x, dp2_y, _, _ = j1.world_pad(pad_map[("J1", "DP2")][1])
    add_seg(dp1_x, dp1_y, dp1_x, 30.00, TRACE_SIG, "F.Cu", "USBC_DP")
    add_seg(dp1_x, 30.00, dp2_x, 30.00, TRACE_SIG, "F.Cu", "USBC_DP")
    add_seg(dp2_x, 30.00, dp2_x, dp2_y, TRACE_SIG, "F.Cu", "USBC_DP")
    add_seg(dp2_x, dp2_y, dp2_x, 27.50, TRACE_SIG, "F.Cu", "USBC_DP")
    gx_dp, gy_dp = snap_pt(dp2_x, 27.50)
    entry_pts[("J1", "DP2")] = (0, gx_dp, gy_dp)
    bridged_skip.add(("J1", "DP1"))

    # U5 & U6 flow-through ESD F.Cu bridges (1<->6 DN, 3<->4 DP)
    for esd_ref in ("U5", "U6"):
        for a_num, b_num in (("1", "6"), ("3", "4")):
            c_esd, pa = pad_map[(esd_ref, a_num)]
            _, pb = pad_map[(esd_ref, b_num)]
            ax, ay, _, _ = c_esd.world_pad(pa)
            bx, by, _, _ = c_esd.world_pad(pb)
            add_seg(ax, ay, bx, by, TRACE_USB, "F.Cu", pa.net)
            bridged_skip.add((esd_ref, b_num))

    for c in comps:
        for p in c.pads:
            wx, wy, _, _ = c.world_pad(p)
            if p.net == "GND" and p.kind == "smd":
                if c.ref == "U1" and p.num == "29":
                    continue
                if c.ref == "U1":
                    if p.num == "1":
                        vx, vy = wx, 1.50
                    else:
                        vx, vy = wx + 1.50, wy
                    add_seg(wx, wy, vx, vy, TRACE_PWR, "F.Cu", "GND")
                    vias.append(Via(round(vx, 3), round(vy, 3), "GND"))
                elif c.ref == "U2":
                    # U2 is rotated 270 deg: compute inward vector from world offsets and step to (vx, vy)
                    dx_w = wx - c.x
                    dy_w = wy - c.y
                    vx = wx + 1.50 if dx_w < -3.0 else (wx - 1.50 if dx_w > 3.0 else wx)
                    vy = wy + 1.50 if dy_w < -3.0 else (wy - 1.50 if dy_w > 3.0 else wy)
                    add_seg(wx, wy, vx, vy, TRACE_SIG, "F.Cu", "GND")
                    vias.append(Via(round(vx, 3), round(vy, 3), "GND"))
                else:
                    vias.append(Via(round(wx, 3), round(wy, 3), "GND"))
                continue

            if not p.net or p.net == "GND" or (c.ref, p.num) in bridged_skip or (c.ref, p.num) in entry_pts:
                continue

            if c.ref == "U2":
                dx_w = wx - c.x
                dy_w = wy - c.y
                fan = 1.75 if p.num == "9" else 1.25
                fx = wx - fan if dx_w < -3.0 else (wx + fan if dx_w > 3.0 else wx)
                fy = wy - fan if dy_w < -3.0 else (wy + fan if dy_w > 3.0 else wy)
                gx, gy = snap_pt(fx, fy)
                add_seg(wx, wy, gx * GRID, gy * GRID, TRACE_SIG, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)
            elif c.ref == "J1" and p.kind == "smd":
                fy = wy - 1.50
                gx, gy = snap_pt(wx, fy)
                w_stub = TRACE_PWR if p.net == "+5V" else TRACE_SIG
                add_seg(wx, wy, gx * GRID, gy * GRID, w_stub, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)
            else:
                gx, gy = snap_pt(wx, wy)
                if abs(wx - gx * GRID) > 0.02 or abs(wy - gy * GRID) > 0.02:
                    add_seg(wx, wy, gx * GRID, gy * GRID, TRACE_SIG, "F.Cu", p.net)
                entry_pts[(c.ref, p.num)] = (0, gx, gy)

    # 2. Exact set-based clearance grids for 0.25 mm autorouting
    valid_cell = [[pt_edge_clearance(x * GRID, y * GRID) >= ROUTE_EDGE_KEEPOUT - 1e-6
                   for x in range(GW)] for y in range(GH)]
    drill_blocked = [[False] * GW for _ in range(GH)]
    for c in comps:
        for p in c.pads:
            if p.kind == "thru_hole" and p.drill > 0:
                wx, wy, _, _ = c.world_pad(p)
                dr = (p.drill + VIA_DRILL) / 2.0 + MIN_DRILL_CLR + 0.02
                x0 = max(0, int(math.floor((wx - dr) / GRID)))
                x1 = min(GW - 1, int(math.ceil((wx + dr) / GRID)))
                y0 = max(0, int(math.floor((wy - dr) / GRID)))
                y1 = min(GH - 1, int(math.ceil((wy + dr) / GRID)))
                for gy in range(y0, y1 + 1):
                    for gx in range(x0, x1 + 1):
                        if math.hypot(gx * GRID - wx, gy * GRID - wy) < dr:
                            drill_blocked[gy][gx] = True

    pad_near: List[List[List[Set[str]]]] = [[[[set()][0] for _ in range(GW)] for _ in range(GH)] for _ in (0, 1)]
    via_pad_near: List[List[List[Set[str]]]] = [[[[set()][0] for _ in range(GW)] for _ in range(GH)] for _ in (0, 1)]
    dyn_track_near: List[List[List[Set[str]]]] = [[[[set()][0] for _ in range(GW)] for _ in range(GH)] for _ in (0, 1)]
    dyn_via_near: List[List[List[Set[str]]]] = [[[[set()][0] for _ in range(GW)] for _ in range(GH)] for _ in (0, 1)]

    max_track_r = TRACE_PWR / 2.0 + ROUTE_CLR
    max_via_r = VIA_OD / 2.0 + ROUTE_CLR

    for c in comps:
        for p in c.pads:
            wx, wy, ww, wh = c.world_pad(p)
            net_tag = p.net if p.net else "__NC__"
            pad_r = max_track_r
            v_r = max_via_r
            x0 = max(0, int(math.floor((wx - ww / 2.0 - v_r) / GRID)))
            x1 = min(GW - 1, int(math.ceil((wx + ww / 2.0 + v_r) / GRID)))
            y0 = max(0, int(math.floor((wy - wh / 2.0 - v_r) / GRID)))
            y1 = min(GH - 1, int(math.ceil((wy + wh / 2.0 + v_r) / GRID)))
            layers_idx = [li for li, ln in ((0, "F.Cu"), (1, "B.Cu")) if ln in p.layers]
            for gy in range(y0, y1 + 1):
                py = gy * GRID
                for gx in range(x0, x1 + 1):
                    px = gx * GRID
                    d = dist_pt_pad(px, py, wx, wy, ww, wh, p.shape)
                    if d < pad_r:
                        for li in layers_idx:
                            pad_near[li][gy][gx].add(net_tag)
                    if d < v_r:
                        for li in layers_idx:
                            via_pad_near[li][gy][gx].add(net_tag)

    def stamp_track(t: Track):
        li = 0 if t.layer == "F.Cu" else 1
        eff_w = max(t.w, net_w(t.net))
        trk_r = eff_w / 2.0 + max_track_r
        via_r = eff_w / 2.0 + max_via_r
        x0 = max(0, int(math.floor((min(t.x1, t.x2) - via_r) / GRID)))
        x1 = min(GW - 1, int(math.ceil((max(t.x1, t.x2) + via_r) / GRID)))
        y0 = max(0, int(math.floor((min(t.y1, t.y2) - via_r) / GRID)))
        y1 = min(GH - 1, int(math.ceil((max(t.y1, t.y2) + via_r) / GRID)))
        for gy in range(y0, y1 + 1):
            py = gy * GRID
            for gx in range(x0, x1 + 1):
                d = dist_pt_seg(gx * GRID, py, t.x1, t.y1, t.x2, t.y2)
                if d < trk_r:
                    dyn_track_near[li][gy][gx].add(t.net)
                if d < via_r:
                    dyn_via_near[li][gy][gx].add(t.net)

    def stamp_via(v: Via):
        trk_r = v.od / 2.0 + max_track_r
        via_r = v.od / 2.0 + max_via_r
        x0 = max(0, int(math.floor((v.x - via_r) / GRID)))
        x1 = min(GW - 1, int(math.ceil((v.x + via_r) / GRID)))
        y0 = max(0, int(math.floor((v.y - via_r) / GRID)))
        y1 = min(GH - 1, int(math.ceil((v.y + via_r) / GRID)))
        for gy in range(y0, y1 + 1):
            py = gy * GRID
            for gx in range(x0, x1 + 1):
                d = math.hypot(gx * GRID - v.x, py - v.y)
                if d < trk_r:
                    dyn_track_near[0][gy][gx].add(v.net)
                    dyn_track_near[1][gy][gx].add(v.net)
                if d < via_r:
                    dyn_via_near[0][gy][gx].add(v.net)
                    dyn_via_near[1][gy][gx].add(v.net)
                if d < v.drill + MIN_DRILL_CLR + 0.02:
                    drill_blocked[gy][gx] = True

    for t in tracks:
        stamp_track(t)
    for v in vias:
        stamp_via(v)

    # Group net terminals (THT pads can be entered on either layer)
    nets: Dict[str, List[Set[Tuple[int, int, int]]]] = {}
    for (ref, pnum), pt in entry_pts.items():
        c_p, pad_obj = pad_map[(ref, pnum)]
        opts = {(0, pt[1], pt[2]), (1, pt[1], pt[2])} if pad_obj.kind == "thru_hole" else {pt}
        nets.setdefault(pad_obj.net, []).append(opts)

    def net_sort_key(item):
        n, term_sets = item
        xs = [next(iter(ts))[1] for ts in term_sets]
        ys = [next(iter(ts))[2] for ts in term_sets]
        span = (max(xs) - min(xs)) + (max(ys) - min(ys))
        is_pwr = 1 if n in ("+3V3", "+5V", "VBUS_HOST") else 0
        return (is_pwr, len(term_sets), span)

    def cell_ok(s: Set[str], net: str) -> bool:
        return not s or (len(s) == 1 and net in s)

    def can_step(li: int, x: int, y: int, net: str) -> bool:
        return (0 <= x < GW and 0 <= y < GH and valid_cell[y][x]
                and cell_ok(pad_near[li][y][x], net)
                and cell_ok(dyn_track_near[li][y][x], net))

    def can_via(x: int, y: int, net: str) -> bool:
        return (0 <= x < GW and 0 <= y < GH and valid_cell[y][x]
                and not drill_blocked[y][x]
                and cell_ok(via_pad_near[0][y][x], net)
                and cell_ok(via_pad_near[1][y][x], net)
                and cell_ok(dyn_via_near[0][y][x], net)
                and cell_ok(dyn_via_near[1][y][x], net))

    dirs = ((1, 0), (-1, 0), (0, 1), (0, -1))
    turn_pen = 2.5
    via_pen = 12.0

    def astar(starts: Set[Tuple[int, int, int]], goals: Set[Tuple[int, int, int]],
              net: str) -> Optional[List[Tuple[int, int, int]]]:
        pq = []
        dist: Dict[Tuple[int, int, int, int], float] = {}
        prev: Dict[Tuple[int, int, int, int], Optional[Tuple[int, int, int, int]]] = {}
        goal_list = list(goals)

        def h(x: int, y: int) -> float:
            return min(abs(x - gx) + abs(y - gy) for _, gx, gy in goal_list)

        for l, x, y in starts:
            st = (l, x, y, 4)
            dist[st] = 0.0
            prev[st] = None
            heapq.heappush(pq, (h(x, y), 0.0, st))

        while pq:
            _, d, cur = heapq.heappop(pq)
            l, x, y, pdir = cur
            if (l, x, y) in goals:
                path = []
                while cur is not None:
                    path.append((cur[0], cur[1], cur[2]))
                    cur = prev[cur]
                return path[::-1]
            if d > dist.get(cur, 1e18):
                continue

            for d_idx, (dx, dy) in enumerate(dirs):
                nx, ny = x + dx, y + dy
                if (l, nx, ny) not in goals and not can_step(l, nx, ny, net):
                    continue
                base = 1.0 if l == 0 else 1.25
                turn = turn_pen if (pdir != 4 and pdir != d_idx) else 0.0
                nxt = (l, nx, ny, d_idx)
                nd = d + base + turn
                if nd < dist.get(nxt, 1e18):
                    dist[nxt] = nd
                    prev[nxt] = cur
                    heapq.heappush(pq, (nd + h(nx, ny), nd, nxt))

            nl = 1 - l
            if can_via(x, y, net):
                nxt = (nl, x, y, 4)
                nd = d + via_pen
                if nd < dist.get(nxt, 1e18):
                    dist[nxt] = nd
                    prev[nxt] = cur
                    heapq.heappush(pq, (nd + h(x, y), nd, nxt))
        return None

    unrouted = 0
    for net, term_sets in sorted(nets.items(), key=net_sort_key):
        # Deduplicate identical terminal sets
        seen_ts: Set[Tuple[Tuple[int, int, int], ...]] = set()
        uniq_terms: List[Set[Tuple[int, int, int]]] = []
        for ts in term_sets:
            key = tuple(sorted(ts))
            if key not in seen_ts:
                seen_ts.add(key)
                uniq_terms.append(ts)
        if len(uniq_terms) < 2:
            continue
        w = net_w(net)

        connected: Set[Tuple[int, int, int]] = set(uniq_terms[0])
        remaining_groups = uniq_terms[1:]

        while remaining_groups:
            goals = set().union(*remaining_groups)
            path = astar(connected, goals, net)
            if path is None:
                print(f"[ROUTER WARN] Could not route net {net} ({len(remaining_groups)} terminals left)")
                unrouted += len(remaining_groups)
                break
            new_tracks_start = len(tracks)
            new_vias_start = len(vias)
            for idx, (l, x, y) in enumerate(path):
                connected.add((l, x, y))
                if idx > 0:
                    pl, px, py = path[idx - 1]
                    if pl != l:
                        vias.append(Via(round(x * GRID, 3), round(y * GRID, 3), net))
                    else:
                        layer_name = "F.Cu" if l == 0 else "B.Cu"
                        if tracks and tracks[-1].net == net and tracks[-1].layer == layer_name and idx > 1:
                            lt = tracks[-1]
                            if (abs(lt.x2 - px * GRID) < 1e-4 and abs(lt.y2 - py * GRID) < 1e-4 and
                                ((abs(lt.x1 - lt.x2) < 1e-4 and px == x) or
                                 (abs(lt.y1 - lt.y2) < 1e-4 and py == y))):
                                lt.x2 = round(x * GRID, 3)
                                lt.y2 = round(y * GRID, 3)
                                continue
                        add_seg(px * GRID, py * GRID, x * GRID, y * GRID, w, layer_name, net)
            for t in tracks[new_tracks_start:]:
                stamp_track(t)
            for v in vias[new_vias_start:]:
                stamp_via(v)
            hit = path[-1]
            remaining_groups = [ts for ts in remaining_groups if hit not in ts]

    return tracks, vias, unrouted


# ---------------------------------------------------------------------------
# Gerber, Excellon, KiCad, BOM, CPL, STL Stencil, SVG Export
# ---------------------------------------------------------------------------

def board_outline_pts(inset: float = 0.0) -> List[Tuple[float, float]]:
    pts = []
    r = max(0.2, CORNER_R - inset)
    corners = [
        (BOARD_W - CORNER_R, BOARD_H - CORNER_R, 0, 90),
        (CORNER_R, BOARD_H - CORNER_R, 90, 180),
        (CORNER_R, CORNER_R, 180, 270),
        (BOARD_W - CORNER_R, CORNER_R, 270, 360),
    ]
    for cx, cy, a0, a1 in corners:
        for step in range(9):
            a = math.radians(a0 + (a1 - a0) * step / 8.0)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    pts.append(pts[0])
    return pts


def gbr_coord(v_mm: float) -> int:
    return int(round(v_mm * 1_000_000))


def _pad_ap_code(get_ap, shape: str, w: float, h: float) -> int:
    if shape == "circle":
        return get_ap("C", w)
    if shape == "oval":
        return get_ap("O", w, h)
    return get_ap("R", w, h)


def _write_gerber_apertures(f, apertures: Dict[Tuple, int]):
    for key, code in apertures.items():
        if key[0] == "C":
            f.write(f"%ADD{code}C,{key[1]:.4f}*%\n")
        elif key[0] == "O":
            f.write(f"%ADD{code}O,{key[1]:.4f}X{key[2]:.4f}*%\n")
        else:
            f.write(f"%ADD{code}R,{key[1]:.4f}X{key[2]:.4f}*%\n")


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
        clr = 0.20
        pour_pts = board_outline_pts(inset=0.45)
        cmds.append("G36*")
        cmds.append(f"X{gbr_coord(pour_pts[0][0])}Y{gbr_coord(BOARD_H - pour_pts[0][1])}D02*")
        for px, py in pour_pts[1:]:
            cmds.append(f"X{gbr_coord(px)}Y{gbr_coord(BOARD_H - py)}D01*")
        cmds.append("G37*")
        cmds.append("%LPC*%")
        for c in comps:
            for p in c.pads:
                if "B.Cu" in p.layers and p.net != "GND":
                    wx, wy, ww, wh = c.world_pad(p)
                    d = _pad_ap_code(get_ap, p.shape, ww + 2 * clr, wh + 2 * clr)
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
            d = _pad_ap_code(get_ap, p.shape, ww, wh)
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
        _write_gerber_apertures(f, apertures)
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
            d = _pad_ap_code(get_ap, p.shape, w, h)
            cmds.append(f"D{d}*")
            cmds.append(f"X{gbr_coord(wx)}Y{gbr_coord(BOARD_H - wy)}D03*")

    with open(path, "w") as f:
        f.write("G04 GSlicer USB-Host Bridge Gerber*\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\n")
        _write_gerber_apertures(f, apertures)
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
            rot_str = f" {c.rot:.1f}" if c.rot else ""
            for p in c.pads:
                nid = net_ids.get(p.net, 0)
                layers_str = " ".join(f'"{l}"' for l in p.layers)
                drill_str = f' (drill {p.drill:.3f})' if p.drill > 0 else ""
                f.write(f'    (pad "{p.num}" {p.kind} {p.shape} (at {p.x:.3f} {p.y:.3f}{rot_str}) '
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
        pour_pts = board_outline_pts(inset=0.45)
        f.write(f'  (zone (net {net_ids["GND"]}) (net_name "GND") (layer "B.Cu") (uuid "{uid()}")\n')
        f.write('    (connect_pads (clearance 0.20))\n    (min_thickness 0.18)\n'
                '    (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.4))\n    (polygon (pts\n')
        for x, y in pour_pts[:-1]:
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
    scale = 14.0
    w_px, h_px = int((BOARD_W + 10) * scale), int((BOARD_H + 10) * scale)
    ox, oy = 5.0, 5.0
    lines = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{w_px}" height="{h_px}" viewBox="0 0 {BOARD_W+10} {BOARD_H+10}">']
    bg = "#120c1a" if mode != "stencil" else "#ffffff"
    lines.append(f'<rect x="0" y="0" width="{BOARD_W+10}" height="{BOARD_H+10}" fill="{bg}"/>')
    pts = " ".join(f"{ox+x:.2f},{oy+y:.2f}" for x, y in board_outline_pts())
    board_fill = "#3b1c5a" if mode != "stencil" else "#b0b8c0"
    stroke_col = "#d4af37" if mode != "stencil" else "#404850"
    lines.append(f'<polygon points="{pts}" fill="{board_fill}" stroke="{stroke_col}" stroke-width="0.25"/>')

    if mode in ("top", "bottom"):
        target_layer = "F.Cu" if mode == "top" else "B.Cu"
        color = "#d4af37" if mode == "top" else "#7ec8f2"
        if mode == "bottom":
            pour_pts = " ".join(f"{ox+x:.2f},{oy+y:.2f}" for x, y in board_outline_pts(inset=0.45))
            lines.append(f'<polygon points="{pour_pts}" fill="#2a4d69" opacity="0.55"/>')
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
                elif p.shape == "oval":
                    rx = min(ww, wh) / 2.0
                    lines.append(f'<rect x="{ox+wx-ww/2:.2f}" y="{oy+wy-wh/2:.2f}" width="{ww:.2f}" height="{wh:.2f}" rx="{rx:.2f}" ry="{rx:.2f}" fill="{color}"/>')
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
                    fs = 1.5 if min(bw, bh) >= 2.5 else 1.05
                    lines.append(f'<rect x="{ox+c.x-bw/2:.2f}" y="{oy+c.y-bh/2:.2f}" width="{bw:.2f}" height="{bh:.2f}" '
                                 f'fill="none" stroke="#ffffff" stroke-width="0.12" opacity="0.72"/>')
                    lines.append(f'<text x="{ox+c.x:.2f}" y="{oy+c.y:.2f}" fill="#ffffff" font-size="{fs:.2f}" '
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


# ---------------------------------------------------------------------------
# Full Connectivity + True-Geometric OSH Park DRC
# ---------------------------------------------------------------------------

def _pad_edge_clr(wx: float, wy: float, ww: float, wh: float, shape: str) -> float:
    if shape == "circle":
        return pt_edge_clearance(wx, wy) - ww / 2.0
    if shape == "oval":
        r = min(ww, wh) / 2.0
        if ww >= wh:
            h = (ww - wh) / 2.0
            return min(pt_edge_clearance(wx - h, wy), pt_edge_clearance(wx + h, wy)) - r
        h = (wh - ww) / 2.0
        return min(pt_edge_clearance(wx, wy - h), pt_edge_clearance(wx, wy + h)) - r
    return min(
        pt_edge_clearance(wx - ww / 2.0, wy - wh / 2.0),
        pt_edge_clearance(wx + ww / 2.0, wy - wh / 2.0),
        pt_edge_clearance(wx - ww / 2.0, wy + wh / 2.0),
        pt_edge_clearance(wx + ww / 2.0, wy + wh / 2.0),
    )


def run_drc_and_connectivity(comps: List[Component], tracks: List[Track],
                             vias: List[Via]) -> Tuple[int, Dict[str, int]]:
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
    gnd_fcu_pads: List[Tuple[str, str, float, float, float, float, str]] = []
    gnd_plane_nodes: List[Tuple[str, float, float]] = []

    for c in comps:
        for p in c.pads:
            if not p.net:
                continue
            wx, wy, ww, wh = c.world_pad(p)
            layers = [l for l in p.layers if l in ("F.Cu", "B.Cu")]
            if p.net == "GND":
                if "B.Cu" in layers:
                    node = ("F.Cu", round(wx, 3), round(wy, 3))
                    parent.setdefault(node, node)
                    gnd_plane_nodes.append(node)
                elif "F.Cu" in layers:
                    node = ("F.Cu", round(wx, 3), round(wy, 3))
                    parent.setdefault(node, node)
                    gnd_fcu_pads.append((c.ref, p.num, wx, wy, ww, wh, p.shape))
                continue
            for l in layers:
                node = (l, round(wx, 3), round(wy, 3))
                parent.setdefault(node, node)
                net_nodes.setdefault(p.net, []).append(node)
            if len(layers) == 2:
                union(("F.Cu", round(wx, 3), round(wy, 3)), ("B.Cu", round(wx, 3), round(wy, 3)))

    for v in vias:
        n1, n2 = ("F.Cu", round(v.x, 3), round(v.y, 3)), ("B.Cu", round(v.x, 3), round(v.y, 3))
        parent.setdefault(n1, n1)
        parent.setdefault(n2, n2)
        union(n1, n2)
        if v.net == "GND":
            gnd_plane_nodes.append(n1)

    for t in tracks:
        n1, n2 = (t.layer, round(t.x1, 3), round(t.y1, 3)), (t.layer, round(t.x2, 3), round(t.y2, 3))
        parent.setdefault(n1, n1)
        parent.setdefault(n2, n2)
        union(n1, n2)

    all_nodes = list(parent.keys())
    for t in tracks:
        n1 = (t.layer, round(t.x1, 3), round(t.y1, 3))
        for node in all_nodes:
            if node[0] == t.layer and dist_pt_seg(node[1], node[2], t.x1, t.y1, t.x2, t.y2) <= t.w / 2.0 + 0.08:
                union(n1, node)

    # Connect track/via/pad nodes whose copper shapes touch on the same layer
    for c in comps:
        for p in c.pads:
            if not p.net:
                continue
            wx, wy, ww, wh = c.world_pad(p)
            for l in p.layers:
                if l not in ("F.Cu", "B.Cu"):
                    continue
                pnode = (l, round(wx, 3), round(wy, 3))
                if pnode not in parent:
                    continue
                for node in all_nodes:
                    if node[0] == l and dist_pt_pad(node[1], node[2], wx, wy, ww, wh, p.shape) <= 0.08:
                        union(pnode, node)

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

    gnd_roots = {find(n) for n in gnd_plane_nodes}
    for ref, pnum, wx, wy, _, _, _ in gnd_fcu_pads:
        r = find(("F.Cu", round(wx, 3), round(wy, 3)))
        if r not in gnd_roots:
            print(f"[CONN WARN] GND SMD pad {ref}.{pnum} ({wx:.2f}, {wy:.2f}) does not reach a B.Cu GND via/THT")
            unconnected += 1

    # Full 7-category + drill-to-drill geometric OSH Park DRC
    errs: Dict[str, int] = {
        "edge": 0, "pad": 0, "t2t": 0, "t2p": 0, "v2p": 0, "v2t": 0, "v2v": 0, "drill": 0
    }

    pads_by_layer: Dict[str, List[Tuple[str, str, str, float, float, float, float, str]]] = {"F.Cu": [], "B.Cu": []}
    for c in comps:
        for p in c.pads:
            wx, wy, ww, wh = c.world_pad(p)
            ec = _pad_edge_clr(wx, wy, ww, wh, p.shape)
            if ec < MIN_EDGE - 1e-6:
                print(f"[EDGE DRC] Pad {c.ref}.{p.num} edge_clr={ec:.3f}mm < {MIN_EDGE:.3f}mm")
                errs["edge"] += 1
            for l in p.layers:
                if l in pads_by_layer:
                    pads_by_layer[l].append((c.ref, p.num, p.net, wx, wy, ww, wh, p.shape))

    for v in vias:
        ec = pt_edge_clearance(v.x, v.y) - v.od / 2.0
        if ec < MIN_EDGE - 1e-6:
            print(f"[EDGE DRC] Via ({v.x:.2f},{v.y:.2f}) {v.net} edge_clr={ec:.3f}mm < {MIN_EDGE:.3f}mm")
            errs["edge"] += 1

    for t in tracks:
        ec = min(pt_edge_clearance(t.x1, t.y1), pt_edge_clearance(t.x2, t.y2)) - t.w / 2.0
        if ec < MIN_EDGE - 1e-6:
            print(f"[EDGE DRC] Track {t.layer} {t.net} ({t.x1:.2f},{t.y1:.2f})->({t.x2:.2f},{t.y2:.2f}) edge_clr={ec:.3f}mm")
            errs["edge"] += 1

    for layer, plist in pads_by_layer.items():
        for i, a in enumerate(plist):
            for b in plist[i + 1:]:
                if a[0] == b[0] or (a[2] and a[2] == b[2]):
                    continue
                gap = dist_pad_pad(a[3:], b[3:])
                if gap < MIN_CLR - 1e-6:
                    print(f"[PAD DRC] {layer} {a[0]}.{a[1]}({a[2]}) <-> {b[0]}.{b[1]}({b[2]}): gap={gap:.3f}mm")
                    errs["pad"] += 1

    tracks_by_layer = {"F.Cu": [t for t in tracks if t.layer == "F.Cu"],
                       "B.Cu": [t for t in tracks if t.layer == "B.Cu"]}
    for layer, tlist in tracks_by_layer.items():
        for i, a in enumerate(tlist):
            for b in tlist[i + 1:]:
                if a.net == b.net:
                    continue
                gap = dist_seg_seg(a.x1, a.y1, a.x2, a.y2, b.x1, b.y1, b.x2, b.y2) - (a.w + b.w) / 2.0
                if gap < MIN_CLR - 1e-6:
                    print(f"[T2T DRC] {layer} {a.net} <-> {b.net}: gap={gap:.3f}mm")
                    errs["t2t"] += 1

    for t in tracks:
        for ref, pnum, pnet, wx, wy, ww, wh, sh in pads_by_layer[t.layer]:
            if pnet == t.net:
                continue
            gap = dist_seg_pad(t.x1, t.y1, t.x2, t.y2, wx, wy, ww, wh, sh) - t.w / 2.0
            if gap < MIN_CLR - 1e-6:
                print(f"[T2P DRC] {t.layer} track {t.net} <-> {ref}.{pnum}({pnet}): gap={gap:.3f}mm")
                errs["t2p"] += 1

    for v in vias:
        for layer in ("F.Cu", "B.Cu"):
            for ref, pnum, pnet, wx, wy, ww, wh, sh in pads_by_layer[layer]:
                if pnet == v.net:
                    continue
                gap = dist_pt_pad(v.x, v.y, wx, wy, ww, wh, sh) - v.od / 2.0
                if gap < MIN_CLR - 1e-6:
                    print(f"[V2P DRC] {layer} via {v.net}({v.x:.2f},{v.y:.2f}) <-> {ref}.{pnum}({pnet}): gap={gap:.3f}mm")
                    errs["v2p"] += 1
            for t in tracks_by_layer[layer]:
                if t.net == v.net:
                    continue
                gap = dist_pt_seg(v.x, v.y, t.x1, t.y1, t.x2, t.y2) - (v.od + t.w) / 2.0
                if gap < MIN_CLR - 1e-6:
                    print(f"[V2T DRC] {layer} via {v.net}({v.x:.2f},{v.y:.2f}) <-> track {t.net}: gap={gap:.3f}mm")
                    errs["v2t"] += 1

    for i, a in enumerate(vias):
        for b in vias[i + 1:]:
            if a.net == b.net:
                continue
            gap = math.hypot(a.x - b.x, a.y - b.y) - (a.od + b.od) / 2.0
            if gap < MIN_CLR - 1e-6:
                print(f"[V2V DRC] via {a.net}({a.x:.2f},{a.y:.2f}) <-> {b.net}({b.x:.2f},{b.y:.2f}): gap={gap:.3f}mm")
                errs["v2v"] += 1

    # Drill-to-drill wall clearance across all drilled holes (vias + THT pads)
    drills: List[Tuple[str, float, float, float]] = [(f"via:{v.net}", v.x, v.y, v.drill) for v in vias]
    for c in comps:
        for p in c.pads:
            if p.kind == "thru_hole" and p.drill > 0:
                wx, wy, _, _ = c.world_pad(p)
                drills.append((f"{c.ref}.{p.num}", wx, wy, p.drill))
    for i, a in enumerate(drills):
        for b in drills[i + 1:]:
            d_wall = math.hypot(a[1] - b[1], a[2] - b[2]) - (a[3] + b[3]) / 2.0
            if d_wall < MIN_DRILL_CLR - 1e-6:
                print(f"[DRILL DRC] {a[0]}({a[1]:.2f},{a[2]:.2f}) <-> {b[0]}({b[1]:.2f},{b[2]:.2f}): wall={d_wall:.3f}mm")
                errs["drill"] += 1

    return unconnected, errs


def main():
    comps = build_design()
    tracks, vias, unrouted = route_board(comps)
    unconnected, errs = run_drc_and_connectivity(comps, tracks, vias)
    f_tracks = sum(1 for t in tracks if t.layer == "F.Cu")
    b_tracks = sum(1 for t in tracks if t.layer == "B.Cu")
    sig_vias = sum(1 for v in vias if v.net != "GND")
    gnd_vias = sum(1 for v in vias if v.net == "GND")

    print(f"Board: {BOARD_W:.1f}x{BOARD_H:.1f}mm ({BOARD_W * BOARD_H:.0f}mm^2), Components: {len(comps)}")
    print(f"Tracks: {len(tracks)} (F.Cu: {f_tracks}, B.Cu: {b_tracks}), Vias: {len(vias)} (sig: {sig_vias}, gnd: {gnd_vias})")
    print(f"Unrouted: {unrouted}, Connectivity issues: {unconnected}, DRC: {errs}")

    if unrouted > 0 or unconnected > 0 or any(v > 0 for v in errs.values()):
        print("FAILED: DRC or connectivity errors detected; refusing to emit fabrication outputs.", file=sys.stderr)
        sys.exit(1)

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
