#!/usr/bin/env python3
"""Copy memory that mocord maps (DSP RAM 0x80000000..0x80E65000, on-chip RAM
0x2000..0x20000) from the phone to PC files. mocord dumps to /tmp on the phone,
busybox nc serves the file and the PC connects (the PC's firewall blocks the
other direction).

  scripts/phone-pull-mem.py ADDR LEN OUTFILE [ADDR LEN OUTFILE ...]     (hex)
"""
import socket
import subprocess
import sys
import time
from pathlib import Path

HOST, PORT = "192.168.7.2", 4741
SH = str(Path(__file__).with_name("phone-sh.py"))
MOCORD = "/tmp/mocord -d /sdcard/.weaveros/mocord"


def sh(cmd):
    return subprocess.run([sys.executable, SH, cmd], capture_output=True, text=True,
                          timeout=90).stdout


def pull(addr, length, out):
    sh(f"{MOCORD} dump:{addr:#x}:{length:#x}:/tmp/pull.bin >/dev/null 2>&1; "
       f"(setsid nc -l -p {PORT} < /tmp/pull.bin >/dev/null 2>&1 &)")
    for _ in range(50):
        try:
            c = socket.create_connection((HOST, PORT), timeout=5)
            break
        except OSError:
            time.sleep(0.2)
    else:
        raise SystemExit(f"phone port {PORT} never opened")
    data = b""
    c.settimeout(20)
    while len(data) < length:
        chunk = c.recv(65536)
        if not chunk:
            break
        data += chunk
    c.close()
    sh("rm -f /tmp/pull.bin")
    Path(out).write_bytes(data)
    print(f"{addr:#x}+{length:#x} -> {out} ({len(data):#x} bytes)")
    if len(data) != length:
        raise SystemExit("short read")


if __name__ == "__main__":
    a = sys.argv[1:]
    if not a or len(a) % 3:
        raise SystemExit(__doc__)
    for i in range(0, len(a), 3):
        pull(int(a[i], 16), int(a[i + 1], 16), a[i + 2])
