#!/usr/bin/env python3
"""PC side of gsmdspd (os/linux/rootfs/src/gsmdspd.c) on the phone's Linux.

The phone is 192.168.7.2 on the USB network; give the PC side 192.168.7.1/24
(scripts/usb-share-internet.sh does it). Then:

  scripts/phone-dsp.py state                     one command, print the answer
  scripts/phone-dsp.py "stop" "state"            several, in one session
  scripts/phone-dsp.py --fw dump/backup-20261106-093440/gsmdsp.bin \
      stop "loadtcp 4730" "start 200" state      firmware streamed, then started
  scripts/phone-dsp.py --save 0x80119670 0x6f8 out.bin   physical memory to a file
  scripts/phone-dsp.py -i                        interactive

The DSP stays as the session left it: gsmdspd keeps /dev/gsmdsp open.
"""
import socket
import sys
import threading
import time

HOST, PORT = "192.168.7.2", 4729


class Dsp:
    def __init__(self, host=HOST, port=PORT):
        self.host = host
        self.s = socket.create_connection((host, port), timeout=10)
        self.f = self.s.makefile("rw", newline="\n")
        self.f.readline()  # banner

    def cmd(self, line, timeout=30):
        """Send one command; return (ok, lines)."""
        self.s.settimeout(timeout)
        self.f.write(line + "\n")
        self.f.flush()
        out = []
        while True:
            r = self.f.readline()
            if not r:
                return False, out + ["(connection closed)"]
            r = r.rstrip("\n")
            if r == "ok":
                return True, out
            if r.startswith("err "):
                return False, out + [r]
            out.append(r)

    def send_file(self, path, port):
        """Push a file into a 'loadtcp PORT' that is waiting on the phone."""
        data = open(path, "rb").read()
        for _ in range(50):
            try:
                c = socket.create_connection((self.host, port), timeout=5)
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise SystemExit(f"phone port {port} never opened")
        c.sendall(data)
        c.close()
        return len(data)

    def recv_to(self, port, path):
        for _ in range(50):
            try:
                c = socket.create_connection((self.host, port), timeout=10)
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise SystemExit(f"phone port {port} never opened")
        with open(path, "wb") as fh:
            while True:
                b = c.recv(65536)
                if not b:
                    break
                fh.write(b)
        c.close()


def main(argv):
    fw = None
    if argv[:1] == ["--fw"]:
        fw, argv = argv[1], argv[2:]
    d = Dsp()
    if argv[:1] == ["--save"]:
        phys, length, path = argv[1], argv[2], argv[3]
        t = threading.Thread(target=d.recv_to, args=(4731, path))
        t.start()
        ok, out = d.cmd(f"psave {phys} {length} #4731", timeout=120)  # gsmdspd reads hex; # = decimal
        t.join()
        print("\n".join(out))
        return 0 if ok else 1
    if argv[:1] == ["-i"]:
        for line in sys.stdin:
            ok, out = d.cmd(line.strip())
            print("\n".join(out + (["ok"] if ok else [])), flush=True)
        return 0
    rc = 0
    for c in argv:
        print(f"> {c}")
        if c.startswith("loadtcp") and fw:
            arg = c.split()[1]   # gsmdspd numbers: hex, or decimal after "#"
            port = int(arg[1:]) if arg.startswith("#") else int(arg, 16)
            t = threading.Thread(target=lambda: print(f"  sent {d.send_file(fw, port)} bytes"))
            t.start()
            ok, out = d.cmd(c, timeout=120)
            t.join()
        else:
            ok, out = d.cmd(c)
        for l in out:
            print("  " + l)
        if not ok:
            rc = 1
            break
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
