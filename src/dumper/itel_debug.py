#!/usr/bin/env python3
"""itel-debug: talk to WeaverOS on the phone over its USB cable (docs/boot-flash-recovery.md).

Plug the phone in normally (no key held) while a WeaverOS debug image runs.
After about 20 s the phone shows up as "WeaverOS USB debug" (1782:4d57) and
the diag strip on the phone shows U3 or U4.

    itel-debug info                  build, uptime, screen size
    itel-debug stats                 every counter once
    itel-debug watch [-i 1] [-o F]   counters every second (changes marked *)
                                     plus new log lines; -o also writes a file
    itel-debug log [-f]              the log ring; -f keeps following it
    itel-debug peek ADDR [LEN] [-w 4]    hex dump (registers: -w 4)
    itel-debug poke ADDR VALUE [-w 4]    write one value
    itel-debug screenshot [out.png]  what the panel shows
    itel-debug key ok|up|down|left|right|l|r|call|end|star|hash|0-9 [...]
    itel-debug census                stock signal census (hosted build)
    itel-debug udev                  print the udev rule (no sudo needed after)

Read-only by default except `poke` and `key`. Nothing here writes flash.
"""
import argparse
import struct
import sys
import time
import zlib

VID, PID = 0x1782, 0x4D57
EP_OUT, EP_IN = 0x06, 0x85
HDR = 8
RESP_MAX = 4096

HELLO, STATS, LOG, PEEK, POKE, SCREEN, KEY, CENSUS = range(1, 9)
STATUS = {0: "ok", 1: "unknown command", 2: "bad arguments", 3: "address not allowed",
          4: "nothing to read", 5: "queue full"}

# Stock key codes (os/userimg/src/lib.rs key_of).
KEYS = {"call": 0x01, "up": 0x04, "down": 0x05, "left": 0x06, "right": 0x07,
        "l": 0x08, "r": 0x09, "ok": 0x0D, "star": 0x2A, "*": 0x2A, "hash": 0x23,
        "#": 0x23, "end": 0x8000, **{str(i): 0x30 + i for i in range(10)}}

UDEV_RULE = ('SUBSYSTEM=="usb", ATTR{idVendor}=="1782", ATTR{idProduct}=="4d57", '
             'MODE="0666", TAG+="uaccess"')


class DebugError(Exception):
    pass


class UsbLink:
    """pyusb transport to the phone."""

    def __init__(self, timeout_ms=3000):
        try:
            import usb.core
            import usb.util
        except ImportError as e:  # pragma: no cover
            raise DebugError("pyusb is missing: pip install pyusb") from e
        self.usb = usb
        backend = None
        try:
            import libusb_package
            backend = libusb_package.get_libusb1_backend()
        except Exception:  # noqa: BLE001
            pass
        dev = usb.core.find(idVendor=VID, idProduct=PID, backend=backend)
        if dev is None:
            raise DebugError(
                "phone not found (1782:4d57).\n"
                "  - Is a WeaverOS debug image running? The strip on the phone shows U<n>:\n"
                "    U0 no cable seen, U1 taking the port, U2 waiting for the PC, U3/U4 ready.\n"
                "  - `lsusb | grep 1782`: 4d01 means stock still has the port.")
        try:
            if dev.is_kernel_driver_active(0):
                dev.detach_kernel_driver(0)
        except Exception:  # noqa: BLE001
            pass
        try:
            dev.set_configuration(1)
            usb.util.claim_interface(dev, 0)
        except usb.core.USBError as e:
            if getattr(e, "errno", None) == 13:
                raise DebugError("no permission for the phone: run with sudo, or install the "
                                 "rule from `itel-debug udev`") from e
            raise DebugError(f"could not open the phone: {e}") from e
        self.dev = dev
        self.timeout = timeout_ms

    def write(self, data: bytes):
        self.dev.write(EP_OUT, data, timeout=self.timeout)

    def read(self) -> bytes:
        try:
            return bytes(self.dev.read(EP_IN, HDR + RESP_MAX + 512, timeout=self.timeout))
        except self.usb.core.USBTimeoutError as e:
            raise DebugError("the phone stopped answering (UI hung is fine; the whole "
                             "kernel or the USB link is not)") from e

    def drain(self):
        """Throw away an answer left over from a killed tool."""
        try:
            while True:
                self.dev.read(EP_IN, HDR + RESP_MAX + 512, timeout=100)
        except Exception:  # noqa: BLE001
            pass


class Phone:
    def __init__(self, link):
        self.link = link
        self.seq = 0
        if hasattr(link, "drain"):
            link.drain()

    def call(self, cmd: int, payload: bytes = b"") -> bytes:
        self.seq = (self.seq + 1) & 0xFF
        req = b"WD" + bytes([cmd, self.seq]) + struct.pack("<H", len(payload)) + b"\0\0" + payload
        self.link.write(req)
        for _ in range(4):
            r = self.link.read()
            if len(r) < HDR or r[:2] != b"wd":
                raise DebugError(f"bad answer from the phone: {r[:16].hex()}")
            if r[3] != self.seq:
                continue  # stale answer to an earlier request
            n = struct.unpack_from("<H", r, 4)[0]
            if r[6]:
                raise DebugError(f"phone says: {STATUS.get(r[6], r[6])}")
            if len(r) < HDR + n:
                raise DebugError("short answer from the phone")
            return r[HDR:HDR + n]
        raise DebugError("answers out of step; run the command again")

    def text(self, cmd: int) -> str:
        return self.call(cmd).decode("utf-8", "replace")

    def stats(self) -> dict:
        out = {}
        for line in self.text(STATS).splitlines():
            k, _, v = line.partition(" ")
            out[k] = v
        return out

    def log(self, cursor: int):
        r = self.call(LOG, struct.pack("<I", cursor))
        start, nxt = struct.unpack_from("<II", r, 0)
        return start, nxt, r[8:]

    def peek(self, addr: int, n: int, width: int = 4) -> bytes:
        out = b""
        while n > 0:
            k = min(n, RESP_MAX)
            out += self.call(PEEK, struct.pack("<IHB", addr, k, width))
            addr += k
            n -= k
        return out

    def poke(self, addr: int, data: bytes, width: int = 4):
        self.call(POKE, struct.pack("<IBB", addr, width, 0) + data)

    def screen(self):
        info = dict(line.split(" ", 1) for line in self.text(HELLO).splitlines() if " " in line)
        w, h = (int(x) for x in info["screen"].split()[:2])
        total, data = w * h * 2, b""
        while len(data) < total:
            chunk = self.call(SCREEN, struct.pack("<IH", len(data), RESP_MAX))
            if not chunk:
                break
            data += chunk
        return w, h, data

    def key(self, code: int, how: int = 2):
        self.call(KEY, struct.pack("<IB", code, how))


def png_rgb565(w: int, h: int, data: bytes) -> bytes:
    rows = []
    for y in range(h):
        row = bytearray(b"\0")
        for x in range(w):
            v = data[(y * w + x) * 2] | data[(y * w + x) * 2 + 1] << 8
            r, g, b = v >> 11, (v >> 5) & 63, v & 31
            row += bytes(((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)))
        rows.append(bytes(row))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))


def hexdump(addr: int, data: bytes, width: int) -> str:
    lines = []
    for off in range(0, len(data), 16):
        row = data[off:off + 16]
        if width == 4:
            words = " ".join(f"{struct.unpack_from('<I', row, i)[0]:08x}" for i in range(0, len(row) - 3, 4))
        elif width == 2:
            words = " ".join(f"{struct.unpack_from('<H', row, i)[0]:04x}" for i in range(0, len(row) - 1, 2))
        else:
            words = " ".join(f"{b:02x}" for b in row)
        asc = "".join(chr(b) if 32 <= b < 127 else "." for b in row)
        lines.append(f"{addr + off:08x}  {words:<48}  {asc}")
    return "\n".join(lines)


def num(s: str) -> int:
    return int(s, 0)


def main(argv=None, link=None, out=sys.stdout) -> int:
    ap = argparse.ArgumentParser(prog="itel-debug", description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("info")
    sub.add_parser("stats")
    sub.add_parser("census")
    sub.add_parser("udev")
    p = sub.add_parser("watch")
    p.add_argument("-i", "--interval", type=float, default=1.0)
    p.add_argument("-o", "--out")
    p.add_argument("-n", "--count", type=int, default=0, help="stop after N samples")
    p = sub.add_parser("log")
    p.add_argument("-f", "--follow", action="store_true")
    p = sub.add_parser("peek")
    p.add_argument("addr", type=num)
    p.add_argument("len", type=num, nargs="?", default=64)
    p.add_argument("-w", "--width", type=int, choices=(1, 2, 4), default=4)
    p = sub.add_parser("poke")
    p.add_argument("addr", type=num)
    p.add_argument("value", type=num)
    p.add_argument("-w", "--width", type=int, choices=(1, 2, 4), default=4)
    p = sub.add_parser("screenshot")
    p.add_argument("file", nargs="?", default=time.strftime("phone-%Y%m%d-%H%M%S.png"))
    p = sub.add_parser("key")
    p.add_argument("keys", nargs="+")
    a = ap.parse_args(argv)

    if a.cmd == "udev":
        print(f"echo '{UDEV_RULE}' | sudo tee /etc/udev/rules.d/51-weaveros-debug.rules\n"
              "sudo udevadm control --reload-rules && sudo udevadm trigger", file=out)
        return 0
    try:
        ph = Phone(link or UsbLink())
        if a.cmd == "info":
            print(ph.text(HELLO), end="", file=out)
        elif a.cmd == "stats":
            print(ph.text(STATS), end="", file=out)
        elif a.cmd == "census":
            print(ph.text(CENSUS), end="", file=out)
        elif a.cmd == "log":
            cur = 0
            while True:
                start, cur, data = ph.log(cur)
                out.write(data.decode("utf-8", "replace"))
                out.flush()
                if not a.follow:
                    if data:
                        continue
                    break
                if not data:
                    time.sleep(0.2)
        elif a.cmd == "watch":
            watch(ph, a, out)
        elif a.cmd == "peek":
            if a.addr % a.width or a.len % a.width:
                raise DebugError(f"address and length must be multiples of {a.width}")
            print(hexdump(a.addr, ph.peek(a.addr, a.len, a.width), a.width), file=out)
        elif a.cmd == "poke":
            ph.poke(a.addr, a.value.to_bytes(a.width, "little"), a.width)
            print(f"{a.addr:08x} <- {a.value:#x}", file=out)
        elif a.cmd == "screenshot":
            w, h, data = ph.screen()
            if len(data) < w * h * 2:
                raise DebugError("screen read came back short")
            with open(a.file, "wb") as f:
                f.write(png_rgb565(w, h, data))
            print(f"{a.file} ({w}x{h})", file=out)
        elif a.cmd == "key":
            for k in a.keys:
                code = KEYS.get(k.lower())
                if code is None:
                    raise DebugError(f"unknown key {k!r}; keys: {' '.join(sorted(KEYS))}")
                ph.key(code)
                time.sleep(0.15)
    except DebugError as e:
        print(f"itel-debug: {e}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 0
    return 0


def watch(ph: Phone, a, out):
    f = open(a.out, "a") if a.out else None
    prev, cur, n = {}, 0, 0
    try:
        start, cur, _ = ph.log(0)
        start, cur, _ = ph.log(max(0, cur - 2048))  # last few lines for context
        while True:
            t = time.strftime("%H:%M:%S")
            s = ph.stats()
            parts = []
            for k, v in s.items():
                mark = "*" if k in prev and prev[k] != v and k not in ("tick", "usb.polls") else ""
                parts.append(f"{k}={v}{mark}")
            line = f"[{t}] " + " ".join(parts)
            lines = [line]
            while True:
                _, cur, data = ph.log(cur)
                if not data:
                    break
                lines += ["  | " + x for x in data.decode("utf-8", "replace").splitlines()]
            for x in lines:
                print(x, file=out)
                if f:
                    f.write(x + "\n")
            out.flush()
            if f:
                f.flush()
            prev = s
            n += 1
            if a.count and n >= a.count:
                break
            time.sleep(a.interval)
    finally:
        if f:
            f.close()


if __name__ == "__main__":
    sys.exit(main())
