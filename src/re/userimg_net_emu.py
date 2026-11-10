#!/usr/bin/env python3
"""Offline check of the hosted build's data path (os/userimg/src/net.c) against
the REAL stock HTTP client code in the phone's UserImg. Never touches the phone.

    python3 -I src/re/userimg_net_emu.py IMAGE HOST_ELF      (needs unicorn)

IMAGE is a built hosted image (stock UserImg + our blob), HOST_ELF the blob's
ELF for symbols. Our compiled code runs in Unicorn and calls the stock
HTTP_InitRequest / HTTP_GetRequest / HTTP_PostRequest / HTTP_HeaderResponse /
HTTP_SslCertResponse / HTTP_CloseRequest for real; the answer signals are
built by the stock HTTP task's own sender functions (http_signal.c) and fed
back to wos_net_signal. Only the kernel (allocator, memcpy, send-signal) and
the modem-facing PDP manager are stubs.

What it proves: the parameter blocks we build are what stock's serializers
expect (our URL, body and content type arrive in the request signal), and the
signal layouts net.c reads are the ones stock writes. What it cannot prove:
that the modem brings the link up, DNS, TCP, TLS. That needs the phone.
"""
import struct
import subprocess
import sys

import unicorn as U
from unicorn.arm_const import *

IMAGE, ELF = sys.argv[1], sys.argv[2]
USER = 0x88000000
RET = 0x70000000
P_APP = 21
HTTP_TASK = 77

sym = {}
for line in subprocess.check_output(["llvm-nm", ELF], text=True).splitlines():
    p = line.split()
    if len(p) == 3:
        sym[p[2]] = int(p[0], 16)

mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
img = open(IMAGE, "rb").read()
mu.mem_map(USER, 0x1200000)
mu.mem_write(USER, img)
mu.mem_map(0x80E00000, 0x81C00000 - 0x80E00000)          # kernel text: stubs only
mu.mem_write(0x80E00000, b"\x70\x47" * ((0x81C00000 - 0x80E00000) // 2))
mu.mem_map(0x81C00000, 0x83000000 - 0x81C00000)          # kernel data, heap
mu.mem_map(0x83000000, 0x100000)                         # stack
mu.mem_map(RET, 0x1000)

rd32 = lambda a: struct.unpack("<I", mu.mem_read(a, 4))[0]
wr32 = lambda a, v: mu.mem_write(a, struct.pack("<I", v & 0xFFFFFFFF))
def cstr(a, n=256):
    b = bytes(mu.mem_read(a, n))
    return b.split(b"\0")[0].decode("latin1")

heap = [0x82100000]
def alloc(n):
    a = heap[0]
    heap[0] += (n + 0x13) & ~7
    mu.mem_write(a, b"\xAA" * n)       # stale garbage: code must clear what it reads
    return a

sent = []        # (code, dest task, address)
calls = []       # stock stubs our code reached
tick = [1000]
unknown = set()

def k_alloc_app(r): return alloc(r[0])
def k_bzero(r): mu.mem_write(r[0], b"\0" * r[1]); return r[0]
def k_memcpy(r): mu.mem_write(r[0], bytes(mu.mem_read(r[1], r[2]))); return r[0]
def k_strlen(r): return len(cstr(r[0], 4096))
def k_strcpy(r): mu.mem_write(r[0], cstr(r[1], 4096).encode("latin1") + b"\0"); return r[0]
def k_send(r):
    sent.append((struct.unpack("<H", mu.mem_read(r[0], 2))[0], r[1], r[0]))
    return 0
KERNEL = {
    0x8151e878: k_alloc_app, 0x8151ea84: k_alloc_app, 0x8151ea6c: k_alloc_app,
    0x8151ebe2: lambda r: 0, 0x8151ebaa: lambda r: 0,
    0x81523b36: k_bzero, 0x81516954: k_bzero,
    0x81519a80: k_memcpy, 0x815227d8: k_memcpy,
    0x81523afc: k_strlen, 0x812d9d0c: k_strcpy,
    0x81523068: lambda r: 0, 0x81523192: lambda r: 0,   # trace
    0x8151c2f2: lambda r: P_APP,                        # SCI_IdentifyThread
    0x8151c35c: lambda r: 0,                            # task check before a send
    0x8151ad70: k_send,
    0x8151e24e: lambda r: tick[0],
}
link = alloc(0x600)
mu.mem_write(link, b"\0" * 0x600)
mu.mem_write(link + 0xd7, b"internet\0")
mu.mem_write(link + 0xf6, b"\x01")
def s_pdp_active(r):
    calls.append(("pdp_active", bytes(mu.mem_read(r[0], 0x6c))))
    return 1
STOCK = {
    0x88aba3c0: s_pdp_active,
    0x88aba59c: lambda r: calls.append(("pdp_deactive", r[0])) or 0,
    0x88385728: lambda r: 0,                            # SIM ready
    0x88393dbc: lambda r: link,
    0x880d3c60: lambda r: HTTP_TASK,                    # the HTTP task's id
}

def hook(uc, addr, size, _):
    fn = KERNEL.get(addr) if addr < 0x82000000 else STOCK.get(addr)
    if fn is None:
        if addr >= 0x88000000:
            return
        unknown.add(addr)
        fn = lambda r: 0
    r = [uc.reg_read(x) for x in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)]
    uc.reg_write(UC_ARM_REG_R0, fn(r) & 0xFFFFFFFF)
    uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))
mu.hook_add(U.UC_HOOK_CODE, hook, begin=0x80E00000, end=0x81C00000)
for a in STOCK:
    mu.hook_add(U.UC_HOOK_CODE, hook, begin=a, end=a + 1)

def call(addr, *args, stack=()):
    sp = 0x830F0000
    for i, v in enumerate(stack):
        wr32(sp + 4 * i, v)
    for reg, v in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3), list(args) + [0] * 4):
        mu.reg_write(reg, v & 0xFFFFFFFF)
    mu.reg_write(UC_ARM_REG_SP, sp)
    mu.reg_write(UC_ARM_REG_LR, RET | 1)
    mu.emu_start(addr | 1, RET, count=2_000_000)
    assert mu.reg_read(UC_ARM_REG_PC) == RET, "did not return: pc %#x" % mu.reg_read(UC_ARM_REG_PC)
    return mu.reg_read(UC_ARM_REG_R0)

def put(b):
    a = alloc(len(b) + 1)
    mu.mem_write(a, b + b"\0")
    return a

# The P_APP thread with a claimed Host in its entry-parameter word.
thread, host = 0x82000100, 0x82010000
wr32(thread - 8, 0x20021201); wr32(thread - 4, P_APP)
wr32(host, 0x484F5354)
wr32(thread + 100, host)
wr32(0x81c21f78, thread)
wr32(0x81c903d4, 0x42595445); wr32(0x81c903d4 + 8, 8 << 20)

fails = []
def check(name, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + name + (("  " + str(detail)) if detail else ""))
    if not ok:
        fails.append(name)

net = call(sym["wos_net"])
check("state block inside the Host", host < net < host + 0x4000, hex(net))
out = alloc(64)
def link_state():
    call(sym["wos_net_status"], out)
    return [rd32(out + 4 * i) for i in range(5)]
def http_state():
    call(sym["wos_http_status"], out)
    return [rd32(out + 4 * i) for i in range(6)]

# ---- data link ---------------------------------------------------------
r = call(sym["wos_net_connect"])
info = [c for c in calls if c[0] == "pdp_active"][-1][1]
w = lambda off: struct.unpack_from("<I", info, off)[0]
check("connect started", r == 0 and link_state()[0] == 1)
check("PDP info as the sales client fills it",
      w(0) == 0x7E57 and cstr(w(4)) == "internet" and w(8) == 0 and w(0xc) == 0 and w(0x10) == 0
      and w(0x54) == 3 and w(0x60) == 0 and w(0x64) == 2 and (w(0x5c) & ~1) == sym["pdp_cb"],
      "apn=%r cb=%#x" % (cstr(w(4)), w(0x5c)))
check("every other PDP info byte is zero",
      all(b == 0 for i, b in enumerate(info) if i // 4 not in (0, 1, 4, 0x54 // 4, 0x5c // 4, 0x64 // 4)))
msg = alloc(0x20); mu.mem_write(msg, b"\0" * 0x20)
wr32(msg + 4, 5); wr32(msg + 0xc, 2); wr32(msg + 0x14, 0)
call(w(0x5c), msg)
check("ACTIVE_CNF brings the link up with its net id", link_state()[0] == 2 and link_state()[4] == 5, link_state())

# ---- stock senders (http_signal.c) build the answers -------------------
def last_sent(code):
    hit = [s for s in sent if s[0] == code]
    assert hit, "stock sent no %#x (sent: %s)" % (code, [hex(s[0]) for s in sent])
    return hit[-1]
def feed(sig):
    tick[0] += 50
    return call(sym["wos_net_signal"], net, sig, tick[0])
SEQ = [0]
def PARAM():
    return 0x574F0000 | SEQ[0]
def stock_init_cnf(ctx, result, module, param):
    req = alloc(0x40); mu.mem_write(req, b"\0" * 0x40)
    wr32(req + 0x10, module); wr32(req + 0x14, param)
    call(0x88bb6916, req, ctx, result)
    return last_sent(0xAD12)[2]
def stock_header_ind(ctx, req_id, code):
    hdr = put(b"HTTP/1.1 200 OK\r\n\r\n")
    call(0x88bb60c6, hdr, 1, ctx, P_APP, stack=(req_id, code, 0, 0, 0, 0, 0, 0, 0))
    return last_sent(0xAD1D)[2]
def stock_data_ind(ctx, req_id, data):
    call(0x88bb6034, 1, ctx, P_APP, req_id, stack=(len(data), put(data), 0))
    return last_sent(0xAD1F)[2]
def stock_ssl_ind(ctx, req_id):
    call(0x88bb6d18, 1, ctx, P_APP, req_id)
    return last_sent(0xAD2C)[2]
def plain(code, ctx, req_id=0, extra=0):
    s = alloc(0x40); mu.mem_write(s, b"\0" * 0x40)
    mu.mem_write(s, struct.pack("<HH", code, 0x40))
    wr32(s + 0xc, HTTP_TASK); wr32(s + 0x10, ctx); wr32(s + 0x14, req_id); wr32(s + 0x18, 1); wr32(s + 0x1c, extra)
    return s
def sig_bytes(s):
    return bytes(mu.mem_read(s, struct.unpack("<H", mu.mem_read(s + 2, 2))[0]))

def start(url, ctype=None, body=None, opt=0):
    r = _start(url, ctype, body, opt)
    if r == 0:
        SEQ[0] += 1
    return r
def _start(url, ctype, body, opt):
    u = put(url)
    if body is None:
        return call(sym["wos_http_start"], u, len(url), 0, 0, stack=(0, 0, opt, 4096))
    return call(sym["wos_http_start"], u, len(url), put(ctype), len(ctype), stack=(put(body), len(body), opt, 4096))

# ---- GET ---------------------------------------------------------------
URL = b"http://example.com/index.html"
sent.clear()
check("GET accepted", start(URL) == 0 and http_state()[0] == 1)
code, dest, s = last_sent(0xAD10)
check("stock HTTP_InitRequest posted INIT_REQ to the HTTP task with our ids and net id",
      dest == HTTP_TASK and rd32(s + 0x10) == 0x7E57 and rd32(s + 0x14) == PARAM() and rd32(s + 0x18 + 0x18) == 5)
other = stock_init_cnf(9, 0, 0x2D, 1)
check("an INIT_CNF for another app is left to stock", feed(other) == 0)
check("our INIT_CNF is taken", feed(stock_init_cnf(42, 0, 0x7E57, PARAM())) == 1)
code, dest, s = last_sent(0xAD14)
blob = sig_bytes(s)
check("stock HTTP_GetRequest serialised our URL, agent and accept strings",
      rd32(s + 0x10) == 42 and URL in blob and b"WeaverOS/1" in blob and b"*/*" in blob and b"utf-8" in blob,
      "%d-byte GET_REQ to task %d" % (len(blob), dest))
check("a signal of another context is left to stock", feed(plain(0xAD1F, 7)) == 0)
feed(plain(0xAD2B, 42, 3))
check("HEADER_IND gives the status", feed(stock_header_ind(42, 3, 200)) == 1 and http_state()[1] == 200, http_state())
check("no header answer for a GET (style was preset)", not [x for x in sent if x[0] == 0xAD1E])
feed(stock_data_ind(42, 3, b"Hello, "))
feed(stock_data_ind(42, 3, b"WeaverOS!"))
check("DATA_IND chunks are collected", http_state()[2] == 16, http_state())
feed(plain(0xAD15, 42, 3))
st = http_state()
check("GET_CNF finishes the request", st[0] == 2 and st[1] == 200 and st[3] == 0, st)
check("the context was closed through stock", last_sent(0xAD11)[1] == HTTP_TASK and rd32(last_sent(0xAD11)[2] + 0x10) == 42)
check("a new request waits for CLOSE_CNF", start(URL) == 14)
feed(plain(0xAD13, 42))
buf = alloc(64)
n = call(sym["wos_http_take"], buf, 64)
check("the body comes out intact", bytes(mu.mem_read(buf, n)) == b"Hello, WeaverOS!" and http_state()[0] == 0)

# ---- POST --------------------------------------------------------------
sent.clear()
BODY = b'{"q":"what time is it"}'
check("POST accepted", start(b"https://itel-hub.onrender.com/agent", b"application/json", BODY) == 0)
feed(stock_init_cnf(43, 0, 0x7E57, PARAM()))
code, dest, s = last_sent(0xAD24)
blob = sig_bytes(s)
check("stock HTTP_PostRequest serialised URL, content type and body",
      b"https://itel-hub.onrender.com/agent" in blob and b"application/json" in blob and BODY in blob,
      "%d-byte POST_REQ" % len(blob))
feed(stock_header_ind(43, 4, 200))
code, dest, s = last_sent(0xAD1E)
check("HEADER_IND of a POST is answered: into a buffer",
      rd32(s + 0x10) == 43 and 4 in (rd32(s + 0x14), rd32(s + 0x18)) and 1 in (rd32(s + 0x14), rd32(s + 0x18)),
      [hex(rd32(s + o)) for o in (0x10, 0x14, 0x18, 0x1c, 0x20)])
feed(stock_data_ind(43, 4, b"x" * 5000))
feed(plain(0xAD25, 43, 4))
st = http_state()
check("an answer longer than the buffer is cut and flagged", st[0] == 2 and st[2] == 4096 and st[5] & 2, st)
feed(plain(0xAD13, 43))
call(sym["wos_http_take"], 0, 0)

# ---- certificate, errors, timeout --------------------------------------
sent.clear()
start(b"https://example.com/")
feed(stock_init_cnf(44, 0, 0x7E57, PARAM()))
feed(stock_ssl_ind(44, 5))
code, dest, s = last_sent(0xAD2D)
st = http_state()
check("an untrusted certificate is refused unless allowed",
      st[0] == 3 and st[3] == 10 and mu.mem_read(s + 0x1c, 1)[0] == 0, st)
feed(plain(0xAD13, 44)); call(sym["wos_http_take"], 0, 0)
sent.clear()
start(b"https://example.com/", opt=1)
feed(stock_init_cnf(45, 0, 0x7E57, PARAM()))
feed(stock_ssl_ind(45, 6))
code, dest, s = last_sent(0xAD2D)
st = http_state()
check("... and accepted, but flagged, when the caller allowed it",
      st[0] == 1 and st[5] & 1 and mu.mem_read(s + 0x1c, 1)[0] == 1 and rd32(s + 0x10) == 45, st)
feed(plain(0xAD1A, 45, 6, 0x17))
st = http_state()
check("ERROR_IND fails the request with stock's code", st[0] == 3 and st[3] == 8 and st[4] == 0x17, st)
feed(plain(0xAD13, 45)); call(sym["wos_http_take"], 0, 0)
start(URL)
tick[0] += 91_000
call(sym["wos_net_tick"], net, tick[0])
st = http_state()
check("a request without progress times out", st[0] == 3 and st[3] == 9, st)
check("a late INIT_CNF after the timeout closes its context",
      feed(stock_init_cnf(46, 0, 0x7E57, PARAM())) == 1 and rd32(last_sent(0xAD11)[2] + 0x10) == 46)
call(sym["wos_http_take"], 0, 0)
check("signals of a context we closed stay ours", feed(plain(0xAD13, 46)) == 1 and feed(plain(0xAD13, 99)) == 0)
start(URL)
old = PARAM()
call(sym["wos_http_cancel"]); call(sym["wos_http_take"], 0, 0)
start(URL)
check("the INIT_CNF of a cancelled request is not taken for the next one",
      feed(stock_init_cnf(47, 0, 0x7E57, old)) == 1 and http_state()[0] == 1
      and rd32(last_sent(0xAD11)[2] + 0x10) == 47 and not [x for x in sent if x[0] == 0xAD14 and rd32(x[2] + 0x10) == 47])
feed(stock_init_cnf(48, 0, 0x7E57, PARAM()))
check("... and its own INIT_CNF still starts it", rd32(last_sent(0xAD14)[2] + 0x10) == 48)
call(sym["wos_http_cancel"]); call(sym["wos_http_take"], 0, 0); feed(plain(0xAD13, 48))
wr32(msg + 0xc, 4)
call(w(0x5c), msg)
check("a DEACTIVE_CNF never changes the state", link_state()[0] == 2)
wr32(msg + 0xc, 5)
call(w(0x5c), msg)
check("a dropped link is reported", link_state()[0] == 3 and link_state()[1] == 12, link_state())
check("no request without the link", start(URL) == 12)

if unknown:
    print("kernel calls answered 0 (not modelled):", ", ".join(hex(a) for a in sorted(unknown)))
print("%d problem(s)" % len(fails))
sys.exit(1 if fails else 0)
