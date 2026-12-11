#!/usr/bin/env python3
"""Renders the app icon from assets/icon/*.svg into the files the builds use:

    packaging/macos/AppIcon.icns      macOS app bundle icon
    packaging/windows/c4studio.ico    Windows .exe, window and taskbar icon

c4studio.svg is the full icon on Apple's icon grid. c4studio-small.svg is a
simplified version for 16-32 px, where the full drawing turns to mush. Windows
icons use the full drawing cropped tighter, since Windows icons have no margin.

Needs rsvg-convert (librsvg) and Pillow. Run from anywhere:
    python3 scripts/make-icons.py
"""
import io
import struct
import subprocess
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
FULL = (ROOT / "assets/icon/c4studio.svg").read_text()
SMALL = (ROOT / "assets/icon/c4studio-small.svg").read_text()
WINDOWS = FULL.replace('viewBox="0 0 1024 1024"', 'viewBox="84 84 856 856"')


def render(svg: str, size: int) -> Image.Image:
    png = subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size)],
        input=svg.encode(), capture_output=True, check=True,
    ).stdout
    return Image.open(io.BytesIO(png)).convert("RGBA")


# icns entry type -> pixel size (PNG data; supported since macOS 10.7)
ICNS_TYPES = [
    (b"icp4", 16), (b"icp5", 32), (b"ic11", 32), (b"ic12", 64), (b"ic07", 128),
    (b"ic13", 256), (b"ic08", 256), (b"ic14", 512), (b"ic09", 512), (b"ic10", 1024),
]


def make_icns(images: dict[int, Image.Image]) -> bytes:
    body = b""
    for kind, size in ICNS_TYPES:
        png = io.BytesIO()
        images[size].save(png, "PNG")
        data = png.getvalue()
        body += kind + struct.pack(">I", len(data) + 8) + data
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def main() -> None:
    # macOS: every slot from 16 to 512@2x. Pixel sizes up to 32 use the small art.
    mac = {s: render(SMALL if s <= 32 else FULL, s) for s in (16, 32, 64, 128, 256, 512, 1024)}
    icns = ROOT / "packaging/macos/AppIcon.icns"
    icns.write_bytes(make_icns(mac))

    win_sizes = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
    win = [render(SMALL if s <= 32 else WINDOWS, s) for s in win_sizes]
    ico = ROOT / "packaging/windows/c4studio.ico"
    win[-1].save(ico, sizes=[(s, s) for s in win_sizes], append_images=win[:-1])

    for path in (icns, ico):
        print(f"wrote {path.relative_to(ROOT)} ({path.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
