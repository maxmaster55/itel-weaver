#!/usr/bin/env python3
"""Rasterise the Glowgrid (pixal_design_system) faces into WeaverOS bitmap
fonts (`assets/*.wf`). Run from anywhere:

    python3 os/living/tools/gen_fonts.py /path/to/pixal_design_system/fonts

Needs Pillow with FreeType. The .ttf files are not copied into the repo,
only the rasterised ASCII glyphs (the faces are SIL OFL 1.1; their licence
texts are copied to assets/fonts-OFL/).

Format (little-endian), read by `text.rs`:

    0  b"WF1\\0"
    4  u8 line height, u8 ascent, u8 first char (32), u8 count (95)
    8  count records of 8 bytes:
         u8 advance, i8 x, i8 y (box offset from the pen / line top),
         u8 w, u8 h, u8 pad, u16 data offset
    .. 4-bit coverage, two pixels a byte (high nibble first), rows padded
       to whole bytes

Pixel faces (Pixelify, Silkscreen, VT323) are thresholded so their edges
stay hard; IBM Plex Sans keeps 16 levels of anti-aliasing.
"""
import os
import shutil
import struct
import sys

from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")

# (output, file, px size, hard edges, extra advance, line height override)
FACES = [
    ("body-12.wf", "IBMPlexSans/IBMPlexSans-Regular.ttf", 12, False, 0, 15),
    ("body-13.wf", "IBMPlexSans/IBMPlexSans-Regular.ttf", 13, False, 0, 17),
    ("body-15.wf", "IBMPlexSans/IBMPlexSans-Regular.ttf", 15, False, 0, 19),
    ("label-8.wf", "Silkscreen/Silkscreen-Regular.ttf", 8, True, 0, 9),
    ("label-16.wf", "Silkscreen/Silkscreen-Regular.ttf", 16, True, 0, 14),
    ("display-16.wf", "PixelifySans/PixelifySans-Bold.ttf", 16, True, 0, 18),
    ("code-16.wf", "VT323/VT323-Regular.ttf", 16, True, 0, 16),
    ("code-32.wf", "VT323/VT323-Regular.ttf", 32, True, 0, 30),
]


def build(path, size, hard, extra, line_h):
    font = ImageFont.truetype(path, size)
    ascent, descent = font.getmetrics()
    lh = line_h or ascent + descent
    # Centre the face's box in the line.
    top = (lh - (ascent + descent)) // 2
    recs, data = [], bytearray()
    for code in range(32, 127):
        ch = chr(code)
        adv = int(round(font.getlength(ch))) + extra
        if ch == " ":
            adv = max(adv, size // 3)  # Pixelify's 3 px space reads as no space
        pad = size
        im = Image.new("L", (adv + 2 * pad, lh + 2 * pad), 0)
        ImageDraw.Draw(im).text((pad, pad + top + ascent), ch, font=font, fill=255, anchor="ls")
        if hard:
            im = im.point(lambda v: 255 if v >= 128 else 0)
        box = im.getbbox()
        if box is None:
            recs.append((adv, 0, 0, 0, 0, len(data)))
            continue
        x0, y0, x1, y1 = box
        w, h = x1 - x0, y1 - y0
        off = len(data)
        for y in range(y0, y1):
            row = [im.getpixel((x, y)) * 15 // 255 for x in range(x0, x1)]
            if len(row) % 2:
                row.append(0)
            for i in range(0, len(row), 2):
                data.append(row[i] << 4 | row[i + 1])
        recs.append((adv, x0 - pad, y0 - pad, w, h, off))
    out = bytearray(b"WF1\0") + bytes([lh, top + ascent, 32, 95])
    for adv, x, y, w, h, off in recs:
        assert off < 65536 and 0 <= adv < 256
        out += struct.pack("<BbbBBBH", adv, x, y, w, h, 0, off)
    return bytes(out + data)


def main():
    src = sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser("~/pixal_design_system/fonts")
    for name, f, size, hard, extra, lh in FACES:
        blob = build(os.path.join(src, f), size, hard, extra, lh)
        with open(os.path.join(ASSETS, name), "wb") as fh:
            fh.write(blob)
        print(f"{name}: {len(blob)} bytes")
    lic = os.path.join(ASSETS, "fonts-OFL")
    os.makedirs(lic, exist_ok=True)
    for d in ("IBMPlexSans", "Silkscreen", "PixelifySans", "VT323"):
        shutil.copy(os.path.join(src, d, "OFL.txt"), os.path.join(lic, d + ".txt"))


if __name__ == "__main__":
    main()
