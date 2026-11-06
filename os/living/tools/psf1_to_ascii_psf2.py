#!/usr/bin/env python3
"""Convert a PSF1 console font with a Unicode table (e.g. Terminus
ter-116n.psf from terminus-font) into a 256-glyph PSF2 whose glyph index is
the character code, which is what living/src/text.rs reads.

    gzip -dc ter-116n.psf.gz > /tmp/in.psf
    tools/psf1_to_ascii_psf2.py /tmp/in.psf assets/ter-116n.psf
"""
import struct, sys

src, dst = sys.argv[1], sys.argv[2]
b = open(src, "rb").read()
assert b[:2] == b"\x36\x04", "not PSF1"
mode, h = b[2], b[3]
n = 512 if mode & 1 else 256
glyphs = [b[4 + i * h: 4 + (i + 1) * h] for i in range(n)]
uni = {}
if mode & 2:  # Unicode table: per glyph, u16 code points, 0xFFFE seq, 0xFFFF end
    p, g = 4 + n * h, 0
    while g < n and p + 1 < len(b):
        (v,) = struct.unpack_from("<H", b, p)
        p += 2
        if v == 0xFFFF:
            g += 1
        elif v != 0xFFFE and v not in uni:
            uni[v] = g
out = []
for c in range(256):
    g = uni.get(c, uni.get(ord("?"), 0)) if c >= 0x20 else 0
    out.append(glyphs[g] if 0x20 <= c < 0x7F else bytes(h))
hdr = struct.pack("<8I", 0x864AB572, 0, 32, 0, 256, h, h, 8)
open(dst, "wb").write(hdr + b"".join(out))
print(f"{dst}: 8x{h}, 256 glyphs")
