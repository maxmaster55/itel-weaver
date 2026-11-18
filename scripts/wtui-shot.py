#!/usr/bin/env python3
"""Raw 240x320 RGB565 (little endian) frame dump -> PNG, scaled 2x.
usage: wtui-shot.py IN.raw OUT.png [scale]   (default 2; used by scripts/wtui-pc.sh)"""
import struct, sys, zlib

W, H = 240, 320


def main():
    src, dst = sys.argv[1], sys.argv[2]
    k = int(sys.argv[3]) if len(sys.argv) > 3 else 2
    data = open(src, "rb").read()
    px = struct.unpack("<%dH" % (W * H), data[: W * H * 2])
    rows = []
    for y in range(H):
        line = bytearray()
        for x in range(W):
            p = px[y * W + x]
            r, g, b = (p >> 11) & 31, (p >> 5) & 63, p & 31
            rgb = bytes(((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)))
            line += rgb * k
        for _ in range(k):
            rows.append(b"\0" + bytes(line))
    raw = b"".join(rows)

    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W * k, H * k, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    open(dst, "wb").write(png)


main()
