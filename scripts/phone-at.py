#!/usr/bin/env python3
"""Send AT commands to stock's modem stack running in mocord on the phone
(`serve:4750` + `txrun:0`, started by scripts/phone-mocord-serve.sh).

  scripts/phone-at.py 'AT+CSQ' 'AT+CREG?'        each command, then its answer
  scripts/phone-at.py --wait 20 'AT+COPS=?'      wait longer for a slow answer
  scripts/phone-at.py --listen 30                just print what the modem says
  scripts/phone-at.py '!call:0x8150AF88:0'       live mocord command (!call, !get, !set)

Never dial or send SMS to a real number unless the owner expects it.
"""
import socket
import sys
import time

HOST, PORT = "192.168.7.2", 4750


def main(argv):
    wait, listen = 3.0, 0.0
    while argv[:1] in (["--wait"], ["--listen"]):
        if argv[0] == "--wait":
            wait = float(argv[1])
        else:
            listen = float(argv[1])
        argv = argv[2:]
    s = socket.create_connection((HOST, PORT), timeout=10)
    s.settimeout(0.3)

    def drain(seconds, stop_on_final):
        end, buf = time.time() + seconds, b""
        while time.time() < end:
            try:
                chunk = s.recv(4096)
            except socket.timeout:
                continue
            if not chunk:
                break
            buf += chunk
            sys.stdout.write(chunk.decode(errors="replace").replace("\r", ""))
            sys.stdout.flush()
            if stop_on_final and (b"OK\r" in buf or b"ERROR" in buf or b"! " in buf):
                time.sleep(0.3)
                try:
                    more = s.recv(4096)
                    sys.stdout.write(more.decode(errors="replace").replace("\r", ""))
                except socket.timeout:
                    pass
                break

    for cmd in argv:
        print(f"> {cmd}")
        s.sendall(cmd.encode() + b"\n")
        drain(wait, True)
        print()
    if listen:
        drain(listen, False)
    s.close()


if __name__ == "__main__":
    main(sys.argv[1:])
