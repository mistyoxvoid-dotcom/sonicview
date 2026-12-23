#!/usr/bin/env python3
"""Rasterises the SonicView icon SVGs into PNGs and the Windows .ico.

packaging/linux/sonicview.svg (the exact SonicView mark traced from the
brand artwork, in ink black on the aqua-to-blue squircle tile) is the icon
everywhere on Linux. sonicview-24.svg and sonicview-16.svg are bolder
variants for tiny sizes. This writes icon-1024.png (macOS .icns source),
crates/app/assets/icon-512.png (window icon), the Windows .ico (PNG entries
for every size) and site/icon.svg.

Needs resvg or rsvg-convert on PATH (or SONICVIEW_ICON_RENDERER pointing at
a resvg-compatible `render <svg> <png> <size>` helper).

    python3 scripts/make-icons.py
"""

import os
import pathlib
import shutil
import struct
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "packaging" / "linux"
ASSETS = ROOT / "crates" / "app" / "assets"


def render(src, dst, size):
    if shutil.which("resvg"):
        subprocess.run(["resvg", "-w", str(size), "-h", str(size), str(src), str(dst)], check=True)
    elif shutil.which("rsvg-convert"):
        subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), str(src), "-o", str(dst)], check=True)
    elif os.environ.get("SONICVIEW_ICON_RENDERER"):
        subprocess.run([os.environ["SONICVIEW_ICON_RENDERER"], str(src), str(dst), str(size)], check=True)
    else:
        raise SystemExit("install resvg or rsvg-convert (or set SONICVIEW_ICON_RENDERER) to render the icons")


def write_ico(svg_for, dst, sizes):
    tmp = pathlib.Path(tempfile.mkdtemp())
    blobs = []
    for size in sizes:
        sp = tmp / f"m{size}.svg"
        sp.write_text(svg_for(size))
        pp = tmp / f"m{size}.png"
        render(sp, pp, size)
        blobs.append((size, pp.read_bytes()))
    out = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    offset = 6 + 16 * len(sizes)
    for size, data in blobs:
        w = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    for _, data in blobs:
        out += data
    dst.write_bytes(out)
    shutil.rmtree(tmp)


def main():
    src = OUT / "sonicview.svg"
    small = {16: OUT / "sonicview-16.svg", 24: OUT / "sonicview-24.svg"}
    for old in OUT.glob("icon-*.png"):
        old.unlink()
    render(src, OUT / "icon-1024.png", 1024)
    render(src, ASSETS / "icon-512.png", 512)
    write_ico(
        lambda s: small.get(s, src).read_text(),
        ASSETS / "sonicview.ico",
        (16, 20, 24, 32, 40, 48, 64, 96, 128, 256),
    )
    shutil.copyfile(src, ROOT / "site" / "icon.svg")
    print("wrote icon-1024.png, icon-512.png, sonicview.ico and site/icon.svg")


if __name__ == "__main__":
    main()
