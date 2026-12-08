#!/usr/bin/env python3
"""Run shell commands on the phone's Linux over the USB network (telnetd -l /bin/sh,
os/linux/rootfs/init) and print their output.

  scripts/phone-sh.py 'uname -a'
  scripts/phone-sh.py --timeout 300 'cd /sdcard && ls'
  scripts/phone-sh.py --live 'slow command'     print output as it arrives
                                                (use for tests that may freeze the phone)

Each argument is one command; output ends at a marker the script echoes.
"""
import re
import socket
import sys
import time

HOST, PORT = "192.168.7.2", 23
IAC = 255


def strip_telnet(data, sock):
    out = bytearray()
    i = 0
    while i < len(data):
        b = data[i]
        if b == IAC and i + 2 < len(data) + 1:
            if i + 1 < len(data) and data[i + 1] in (251, 252, 253, 254):   # WILL WONT DO DONT
                if i + 2 < len(data):
                    opt = data[i + 2]
                    # refuse everything: DONT for WILL, WONT for DO
                    reply = 254 if data[i + 1] in (251, 252) else 252
                    sock.sendall(bytes([IAC, reply, opt]))
                i += 3
                continue
            i += 2
            continue
        out.append(b)
        i += 1
    return bytes(out)


def main(argv):
    timeout = 60.0
    live = False
    while argv[:1] in (["--timeout"], ["--live"]):
        if argv[0] == "--live":
            live = True
            argv = argv[1:]
        else:
            timeout = float(argv[1])
            argv = argv[2:]
    s = socket.create_connection((HOST, PORT), timeout=10)
    s.settimeout(0.5)
    time.sleep(0.5)
    try:
        strip_telnet(s.recv(65536), s)          # banner / prompt
    except socket.timeout:
        pass
    rc = 0
    for cmd in argv:
        marker = f"__DONE_{int(time.time() * 1000)}__"
        s.sendall(f"{cmd}\necho {marker} $?\n".encode())
        buf = b""
        end = time.time() + timeout
        done = re.compile(re.escape(marker).encode() + rb" (\d+)\r?\n")
        while not done.search(buf):
            if time.time() > end:
                if not live:
                    print(buf.decode(errors="replace"))
                raise SystemExit(f"timeout after {timeout} s: {cmd}")
            try:
                chunk = s.recv(65536)
            except socket.timeout:
                continue
            if not chunk:
                break
            new = strip_telnet(chunk, s)
            buf += new
            if live:
                sys.stdout.write(new.decode(errors="replace").replace("\r", ""))
                sys.stdout.flush()
        if live:
            last = [ln for ln in buf.decode(errors="replace").replace("\r", "").split("\n")
                    if ln.startswith(marker)]
            if last:
                rc = int(last[-1].split()[-1])
            continue
        text = buf.decode(errors="replace").replace("\r", "")
        lines = text.split("\n")
        # drop the echoed command line and the prompt noise
        body = [ln for ln in lines if marker not in ln and ln.strip() != cmd.strip()
                and not ln.startswith("/ # ")]
        last = [ln for ln in lines if ln.startswith(marker)]
        print("\n".join(body).strip("\n"))
        if last:
            rc = int(last[-1].split()[-1])
    s.close()
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
