#!/usr/bin/env python3
"""Copy files from the PC to the phone's Linux over the USB network.

  scripts/phone-push.py LOCAL_FILE PHONE_PATH [LOCAL_FILE PHONE_PATH ...]

The phone listens with busybox nc (started over telnet, scripts/phone-sh.py);
the PC connects to it, so the PC's firewall does not matter. Each file is
checked with sha256sum on the phone afterwards.
"""
import hashlib
import socket
import subprocess
import sys
import time
from pathlib import Path

HOST = "192.168.7.2"
PORT = 4740
SH = str(Path(__file__).with_name("phone-sh.py"))


def phone(*cmds, timeout=120):
    r = subprocess.run([sys.executable, SH, "--timeout", str(timeout), *cmds],
                       capture_output=True, text=True, timeout=timeout + 30)
    return r.stdout


def push(local, remote):
    data = Path(local).read_bytes()
    want = hashlib.sha256(data).hexdigest()
    # background listener on the phone; the telnet command returns at once
    phone(f"mkdir -p $(dirname {remote}); setsid nc -l -p {PORT} > {remote}.part </dev/null 2>/dev/null &")
    for _ in range(50):
        try:
            c = socket.create_connection((HOST, PORT), timeout=5)
            break
        except OSError:
            time.sleep(0.2)
    else:
        raise SystemExit(f"phone port {PORT} never opened")
    c.settimeout(600)                    # a slow SD card takes its time
    c.sendall(data)
    c.shutdown(socket.SHUT_WR)
    c.close()
    time.sleep(1)
    got = ""
    for _ in range(30 + len(data) // 500000):
        out = phone(f"sha256sum {remote}.part")
        got = out.split()[0] if out.split() else ""
        if got == want:
            break
        time.sleep(1)
    if got != want:
        raise SystemExit(f"{remote}: sha256 {got[:16]} != {want[:16]}")
    phone(f"mv {remote}.part {remote}")
    print(f"{local} -> {remote} ({len(data)} bytes, sha256 {want[:16]} ok)")


def main(argv):
    if not argv or len(argv) % 2:
        raise SystemExit(__doc__)
    for i in range(0, len(argv), 2):
        push(argv[i], argv[i + 1])


if __name__ == "__main__":
    main(sys.argv[1:])
