#!/usr/bin/env python3
"""Collect a full diagnostic log bundle from the phone over USB telnet (192.168.7.2:23).

Zero external dependencies (Python 3 stdlib only). Works on any Linux/Windows PC
connected directly to the phone over USB (192.168.7.2), or through an SSH tunnel:

  python3 phone-collect-logs.py
  PHONE_HOST=127.0.0.1 PHONE_PORT=2323 python3 phone-collect-logs.py -o report.txt
"""
import argparse
import datetime
import os
import re
import socket
import sys
import time
from pathlib import Path

IAC = 255


def strip_telnet(data: bytes, sock: socket.socket) -> bytes:
    out = bytearray()
    i = 0
    while i < len(data):
        b = data[i]
        if b == IAC:
            if i + 1 < len(data) and data[i + 1] in (251, 252, 253, 254):
                if i + 2 < len(data):
                    opt = data[i + 2]
                    reply = 254 if data[i + 1] in (251, 252) else 252
                    sock.sendall(bytes([IAC, reply, opt]))
                i += 3
                continue
            i += 2
            continue
        out.append(b)
        i += 1
    return bytes(out)


class PhoneShell:
    def __init__(self, host: str, port: int):
        self.sock = socket.create_connection((host, port), timeout=10)
        self.sock.settimeout(0.5)
        time.sleep(0.5)
        try:
            strip_telnet(self.sock.recv(65536), self.sock)
        except socket.timeout:
            pass

    def run(self, cmd: str, timeout: float = 30.0) -> str:
        marker = f"__DONE_{int(time.time() * 1000)}_{os.getpid()}__"
        self.sock.sendall(f"{cmd}\necho {marker} $?\n".encode())
        buf = b""
        end = time.time() + timeout
        done = re.compile(re.escape(marker).encode() + rb" (\d+)\r?\n")
        while not done.search(buf):
            if time.time() > end:
                return buf.decode(errors="replace") + f"\n[TIMEOUT after {timeout}s]\n"
            try:
                chunk = self.sock.recv(65536)
            except socket.timeout:
                continue
            if not chunk:
                break
            buf += strip_telnet(chunk, self.sock)
        text = buf.decode(errors="replace").replace("\r", "")
        lines = [
            ln
            for ln in text.split("\n")
            if marker not in ln and ln.strip() != cmd.strip() and not ln.startswith("/ # ")
        ]
        return "\n".join(lines).strip("\n")

    def close(self) -> None:
        self.sock.close()


CHECKS = [
    ("SYSTEM & KERNEL", "uname -a; uptime; cat /proc/cmdline"),
    ("MEMORY & SWAP", "free -m 2>/dev/null || free; grep -E 'MemTotal|MemFree|MemAvailable|SwapTotal|SwapFree|Mlocked' /proc/meminfo; cat /proc/swaps"),
    ("MOUNTS & TMPFS", "df -h /tmp /run /sdcard 2>/dev/null; mount | grep -E 'tmpfs|sdcard'"),
    ("PROCESSES & ZOMBIES", "ps | awk '$4 ~ /Z/ || $3 ~ /Z/ {z++} END{print \"zombies:\", z+0}'; ps"),
    ("NETWORK & DNS", "ip -4 addr; ip route; cat /etc/resolv.conf 2>/dev/null"),
    ("PHONED STATUS", "sh /sdcard/.weaveros/mocord/phoned status 2>&1 || true"),
    ("MODEM AT & GPRS STATE", "for c in 'AT+CREG?' 'AT+CGREG?' 'AT+CGATT?' 'AT+CGACT?' '!calls' '!datasim'; do echo \"=== $c ===\"; atc -t 8 \"$c\" 2>&1; done"),
    ("GPRS PER-SIM DATA FLAG ([[0x81C49E5C]]+4601)", "p=$(atc -t 5 '!get:0x81C49E5C' 2>/dev/null | sed -n 's/.*= \\([0-9a-fx]*\\).*/\\1/p'); echo \"ptr0=$p\"; [ -n \"$p\" ] && [ \"$p\" != 0 ] && atc -t 5 \"!get:$(printf '0x%x' $((p + 4600)))\" 2>&1 || true"),
    ("USBMODE & AUDIO/PMIC SYSFS", "usbmode status 2>&1; cat /sys/devices/platform/40600000.pmic/watchdog 2>/dev/null; ls -la /tmp /run 2>/dev/null"),
    ("DMESG (KERNEL & DRIVERS)", "dmesg | tail -n 300"),
    ("/tmp/phoned.log (tail 200)", "tail -n 200 /tmp/phoned.log 2>/dev/null || echo '(missing)'"),
    ("/tmp/mocord.log (tail 300)", "tail -n 300 /tmp/mocord.log 2>/dev/null || echo '(missing)'"),
    ("/tmp/wtui.log (tail 200)", "tail -n 200 /tmp/wtui.log 2>/dev/null || echo '(missing)'"),
    ("/tmp/wcnd.log (tail 100)", "tail -n 100 /tmp/wcnd.log 2>/dev/null || echo '(missing)'"),
]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--host", default=os.environ.get("PHONE_HOST", "192.168.7.2"))
    ap.add_argument("--port", type=int, default=int(os.environ.get("PHONE_PORT", "23")))
    ap.add_argument("-o", "--out", help="Output report file path")
    args = ap.parse_args()

    ts = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    out_path = Path(args.out or f"phone-logs-{ts}.txt")

    print(f"Connecting to phone at {args.host}:{args.port} ...")
    sh = PhoneShell(args.host, args.port)
    parts = [f"# WeaverOS Phone Log Report — {ts} ({args.host}:{args.port})\n"]
    try:
        for title, cmd in CHECKS:
            print(f"  collecting: {title}")
            res = sh.run(cmd)
            parts.append(f"\n==================== {title} ====================\n{res}\n")
    finally:
        sh.close()

    out_path.write_text("".join(parts), encoding="utf-8")
    print(f"Saved report ({out_path.stat().st_size} bytes) to: {out_path.resolve()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
