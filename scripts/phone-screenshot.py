#!/usr/bin/env python3
"""Screenshot of the phone's LCD (/dev/fb0, 240x320 RGB565) as a PNG.

    scripts/phone-screenshot.py OUT.png [KEYS]

KEYS (optional) are first sent to wtui's test FIFO /tmp/wtui.keys (the
letters of wtui --host: 0-9 * # o=OK u d l r arrows [=left soft ]=right soft
g=green e=red), then the picture is taken after a short wait.
"""
import socket, struct, subprocess, sys, time, zlib

PHONE, PORT = "192.168.7.2", 4762
here = __file__.rsplit("/", 1)[0]


def sh(cmd):
    subprocess.run([sys.executable, f"{here}/phone-sh.py", cmd], capture_output=True, timeout=30)


def png(raw, path, scale=2):
    W, H = 240, 320
    rows = []
    for y in range(H):
        r = bytearray()
        for x in range(W):
            v = struct.unpack_from("<H", raw, (y * W + x) * 2)[0]
            r += bytes([((v >> 11) & 31) * 255 // 31, ((v >> 5) & 63) * 255 // 63, (v & 31) * 255 // 31]) * scale
        rows += [b"\0" + bytes(r)] * scale

    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d))

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W * scale, H * scale, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))


def main():
    out = sys.argv[1]
    if len(sys.argv) > 2:
        for ch in sys.argv[2]:  # one key at a time, like a person
            sh(f"printf '%s' '{ch}' > /tmp/wtui.keys")
            time.sleep(0.25)
        time.sleep(0.8)
    # the phone listens, the PC connects (PC-inbound is firewalled)
    sh(f"(head -c 153600 /dev/fb0 | nc -l -p {PORT} &) ; sleep 0.3")
    data = b""
    for _ in range(20):
        try:
            with socket.create_connection((PHONE, PORT), timeout=5) as s:
                while chunk := s.recv(65536):
                    data += chunk
            break
        except OSError:
            time.sleep(0.3)
    if len(data) != 153600:
        sys.exit(f"got {len(data)} bytes")
    png(data, out)
    print(out)


main()
