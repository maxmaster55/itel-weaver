/* WeaverOS USB debug link: log ring and request handling (no hardware).
 * See usbdbg.h. Built into the hosted UserImg blob (no .data/.bss, strict
 * alignment), the WeaverOS-only RAM image, and the host tests
 * (os/usbdbg/tests). */
#include "usbdbg.h"

#ifdef WOS_USB_TEST
uintptr_t wos_dbg_test_ptr(uint32_t a); /* host tests: phone address -> test buffer */
#define MEMPTR(a) wos_dbg_test_ptr(a)
#else
#define MEMPTR(a) ((uintptr_t)(a))
#endif

static void zero(void *p, size_t n) {
    volatile uint8_t *b = (volatile uint8_t *)p; /* no memset call: freestanding */
    while (n--) *b++ = 0;
}

static uint32_t get32(const uint8_t *p) {
    return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}
static uint32_t get16(const uint8_t *p) { return (uint32_t)p[0] | (uint32_t)p[1] << 8; }
static void put32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v; p[1] = (uint8_t)(v >> 8); p[2] = (uint8_t)(v >> 16); p[3] = (uint8_t)(v >> 24);
}

void wos_dbg_init(WosDbg *d) {
    zero(d, sizeof *d);
    d->magic = WOS_DBG_MAGIC;
    d->enabled = 1;
}

/* ------------------------------------------------------------ formatting */

static char *put_u(char *o, const char *end, uint32_t v, unsigned base, int width, char padc, int upper) {
    char t[12]; int n = 0;
    const char *dig = upper ? "0123456789ABCDEF" : "0123456789abcdef";
    do { t[n++] = dig[v % base]; v /= base; } while (v && n < 12);
    while (width > n && o < end) { *o++ = padc; width--; }
    while (n && o < end) *o++ = t[--n];
    return o;
}

size_t wos_dbg_vformat(char *buf, size_t cap, const char *fmt, va_list ap) {
    if (!buf || !cap) return 0;
    char *o = buf; const char *end = buf + cap - 1;
    while (*fmt && o < end) {
        char c = *fmt++;
        if (c != '%') { *o++ = c; continue; }
        char padc = ' '; int width = 0;
        if (*fmt == '0') { padc = '0'; fmt++; }
        while (*fmt >= '0' && *fmt <= '9') width = width * 10 + (*fmt++ - '0');
        if (*fmt == 'l') fmt++; /* %lu, %lx: same 32-bit values */
        c = *fmt;
        if (!c) break;
        fmt++;
        switch (c) {
        case 'd': {
            int v = va_arg(ap, int);
            uint32_t u = (uint32_t)v;
            if (v < 0) { if (o < end) *o++ = '-'; u = 0u - u; if (width) width--; }
            o = put_u(o, end, u, 10, width, padc, 0);
            break;
        }
        case 'u': o = put_u(o, end, va_arg(ap, unsigned), 10, width, padc, 0); break;
        case 'x': o = put_u(o, end, va_arg(ap, unsigned), 16, width, padc, 0); break;
        case 'X': o = put_u(o, end, va_arg(ap, unsigned), 16, width, padc, 1); break;
        case 'p':
            if (o + 2 <= end) { *o++ = '0'; *o++ = 'x'; }
            o = put_u(o, end, (uint32_t)(uintptr_t)va_arg(ap, void *), 16, 8, '0', 0);
            break;
        case 'c': *o++ = (char)va_arg(ap, int); break;
        case 's': {
            const char *s = va_arg(ap, const char *);
            if (!s) s = "(null)";
            while (*s && o < end) *o++ = *s++;
            break;
        }
        case '%': *o++ = '%'; break;
        default: if (o + 2 <= end) { *o++ = '%'; *o++ = c; } break;
        }
    }
    *o = 0;
    return (size_t)(o - buf);
}

size_t wos_dbg_format(char *buf, size_t cap, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    size_t n = wos_dbg_vformat(buf, cap, fmt, ap);
    va_end(ap);
    return n;
}

char *wos_dbg_put(char *o, const char *end, const char *name, uint32_t v) {
    if (o >= end) return o;
    return o + wos_dbg_format(o, (size_t)(end - o) + 1u, "%s %u\n", name, v);
}

char *wos_dbg_puthex(char *o, const char *end, const char *name, uint32_t v) {
    if (o >= end) return o;
    return o + wos_dbg_format(o, (size_t)(end - o) + 1u, "%s 0x%08x\n", name, v);
}

/* ------------------------------------------------------------- log ring */

/* Reserve n bytes of the ring. Lines come from the UI task and from the USB
 * poll (timer context, which can preempt it), so the reservation runs with
 * IRQs masked for a few instructions. Not ldrex/strex: the exclusive monitor
 * is not guaranteed on every memory type this runs on (WeaverOS-only build).
 * In user mode cpsid is ignored; then a rare race garbles one line. */
static uint32_t ring_reserve(WosDbg *d, uint32_t n) {
#if defined(__arm__)
    uint32_t psr;
    __asm__ volatile("mrs %0, cpsr\n\tcpsid i" : "=r"(psr) :: "memory");
    uint32_t h = d->head;
    d->head = h + n;
    __asm__ volatile("msr cpsr_c, %0" :: "r"(psr) : "memory");
    return h;
#else
    uint32_t h = d->head;
    d->head = h + n;
    return h;
#endif
}

#define LINE_MAX 200u /* per ring line; longer text is split (small timer stack) */

void wos_dbg_write(WosDbg *d, uint32_t now, const char *s, size_t n) {
    if (!d || d->magic != WOS_DBG_MAGIC || !s) return;
    if (n > 2048u) { n = 2048u; d->dropped++; }
    do {
        size_t part = n > LINE_MAX ? LINE_MAX : n;
        char line[16 + LINE_MAX + 1];
        size_t k = wos_dbg_format(line, 16, "%u.%03u ", now / 1000u, now % 1000u);
        for (size_t i = 0; i < part; i++) line[k + i] = s[i];
        k += part;
        line[k++] = '\n';
        uint32_t h = ring_reserve(d, (uint32_t)k);
        for (size_t i = 0; i < k; i++) d->ring[(h + i) & (WOS_DBG_RING - 1u)] = line[i];
        s += part;
        n -= part;
    } while (n);
}

void wos_dbg_vprintf(WosDbg *d, uint32_t now, const char *fmt, va_list ap) {
    if (!d || d->magic != WOS_DBG_MAGIC) return;
    char line[200];
    size_t n = wos_dbg_vformat(line, sizeof line, fmt, ap);
    wos_dbg_write(d, now, line, n);
}

void wos_dbg_printf_raw(WosDbg *d, uint32_t now, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    wos_dbg_vprintf(d, now, fmt, ap);
    va_end(ap);
}

/* ------------------------------------------------------------- requests */

static size_t answer(uint8_t *out, uint8_t cmd, uint8_t seq, uint8_t status, size_t len) {
    out[0] = 'w'; out[1] = 'd'; out[2] = cmd; out[3] = seq;
    out[4] = (uint8_t)len; out[5] = (uint8_t)(len >> 8);
    out[6] = status; out[7] = 0;
    return WOS_DBG_HDR + len;
}

/* Read memory the way registers want it: aligned words where possible. */
static void peek(uint8_t *dst, uint32_t addr, uint32_t len, uint32_t width) {
    if (width == 4u) {
        for (uint32_t i = 0; i < len; i += 4u) put32(dst + i, *(volatile uint32_t *)MEMPTR(addr + i));
    } else if (width == 2u) {
        for (uint32_t i = 0; i < len; i += 2u) {
            uint16_t v = *(volatile uint16_t *)MEMPTR(addr + i);
            dst[i] = (uint8_t)v; dst[i + 1] = (uint8_t)(v >> 8);
        }
    } else {
        for (uint32_t i = 0; i < len; i++) dst[i] = *(volatile uint8_t *)MEMPTR(addr + i);
    }
}

static void poke(uint32_t addr, const uint8_t *src, uint32_t len, uint32_t width) {
    if (width == 4u) {
        for (uint32_t i = 0; i < len; i += 4u) *(volatile uint32_t *)MEMPTR(addr + i) = get32(src + i);
    } else if (width == 2u) {
        for (uint32_t i = 0; i < len; i += 2u) *(volatile uint16_t *)MEMPTR(addr + i) = (uint16_t)get16(src + i);
    } else {
        for (uint32_t i = 0; i < len; i++) *(volatile uint8_t *)MEMPTR(addr + i) = src[i];
    }
}

static int width_ok(uint32_t addr, uint32_t len, uint32_t width) {
    if (width != 1u && width != 2u && width != 4u) return 0;
    return (addr & (width - 1u)) == 0 && (len & (width - 1u)) == 0;
}

int wos_dbg_key_take(WosDbg *d, uint32_t *code, int *down) {
    if (!d || d->magic != WOS_DBG_MAGIC || d->kq_r == d->kq_w) return 0;
    uint32_t v = d->kq[d->kq_r % WOS_DBG_KEYQ];
    d->kq_r = d->kq_r + 1u;
    *code = v & 0xffffu;
    *down = (int)(v >> 16) & 1;
    return 1;
}

static int key_put(WosDbg *d, uint32_t code, uint32_t down) {
    if (d->kq_w - d->kq_r >= WOS_DBG_KEYQ) return 0;
    d->kq[d->kq_w % WOS_DBG_KEYQ] = (code & 0xffffu) | (down & 1u) << 16;
    __asm__ volatile("" ::: "memory");
    d->kq_w = d->kq_w + 1u;
    return 1;
}

size_t wos_dbg_handle(WosDbg *d, const uint8_t *req, size_t n, uint8_t *out, size_t cap) {
    if (cap < WOS_DBG_HDR + WOS_DBG_RESP_MAX || n < WOS_DBG_HDR) return 0;
    uint8_t cmd = req[2], seq = req[3];
    uint32_t len = get16(req + 4);
    const uint8_t *p = req + WOS_DBG_HDR;
    uint8_t *o = out + WOS_DBG_HDR;
    if (req[0] != 'W' || req[1] != 'D' || n < WOS_DBG_HDR + len)
        return answer(out, cmd, seq, WOS_DBG_EARGS, 0);

    switch (cmd) {
    case WOS_DBG_HELLO: {
        uint32_t w = 0, h = 0;
        (void)wos_dbg_port_screen(d, &w, &h);
        size_t k = wos_dbg_format((char *)o, WOS_DBG_RESP_MAX,
            "proto %u\nbuild %s\nuptime_ms %u\nscreen %u %u rgb565\nlog_ring %u\nlog_head %u\n",
            WOS_DBG_PROTO, wos_dbg_port_build(d), wos_dbg_port_now(d), w, h, WOS_DBG_RING, d->head);
        return answer(out, cmd, seq, WOS_DBG_OK, k);
    }
    case WOS_DBG_STATS: {
        char *s = (char *)o, *end = s + WOS_DBG_RESP_MAX - 1;
        s = wos_dbg_put(s, end, "tick", wos_dbg_port_now(d));
        s += wos_dbg_port_stats(d, s, (size_t)(end - s) + 1u);
        s = wos_usb_stats(d, s, end);
        s = wos_dbg_put(s, end, "log.head", d->head);
        s = wos_dbg_put(s, end, "log.dropped", d->dropped);
        return answer(out, cmd, seq, WOS_DBG_OK, (size_t)(s - (char *)o));
    }
    case WOS_DBG_CENSUS: {
        size_t k = wos_dbg_port_census(d, (char *)o, WOS_DBG_RESP_MAX);
        return answer(out, cmd, seq, k ? WOS_DBG_OK : WOS_DBG_ENONE, k);
    }
    case WOS_DBG_LOG: {
        if (len < 4u) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        uint32_t head = d->head;
        uint32_t from = get32(p);
        /* Leave out the oldest 1 KB: a line being written (at most ~530
         * bytes, wos_dbg_write) may be overwriting it right now. */
        uint32_t keep = WOS_DBG_RING - 1024u;
        uint32_t oldest = head > keep ? head - keep : 0u;
        if (from > head || from < oldest) from = oldest; /* phone restarted, or the PC fell behind */
        uint32_t k = head - from;
        if (k > WOS_DBG_RESP_MAX - 8u) k = WOS_DBG_RESP_MAX - 8u;
        put32(o, from);
        put32(o + 4, from + k);
        for (uint32_t i = 0; i < k; i++) o[8 + i] = (uint8_t)d->ring[(from + i) & (WOS_DBG_RING - 1u)];
        return answer(out, cmd, seq, WOS_DBG_OK, 8u + k);
    }
    case WOS_DBG_PEEK: {
        if (len < 7u) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        uint32_t addr = get32(p), k = get16(p + 4), width = p[6];
        if (!k || k > WOS_DBG_RESP_MAX || !width_ok(addr, k, width))
            return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        if (!wos_dbg_port_addr_ok(d, addr, k, 0)) return answer(out, cmd, seq, WOS_DBG_EDENIED, 0);
        peek(o, addr, k, width);
        return answer(out, cmd, seq, WOS_DBG_OK, k);
    }
    case WOS_DBG_POKE: {
        if (len < 7u) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        uint32_t addr = get32(p), width = p[4], k = len - 6u;
        if (!width_ok(addr, k, width)) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        if (!wos_dbg_port_addr_ok(d, addr, k, 1)) return answer(out, cmd, seq, WOS_DBG_EDENIED, 0);
        poke(addr, p + 6, k, width);
        return answer(out, cmd, seq, WOS_DBG_OK, 0);
    }
    case WOS_DBG_SCREEN: {
        if (len < 6u) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        uint32_t w = 0, h = 0;
        const uint16_t *px = wos_dbg_port_screen(d, &w, &h);
        if (!px) return answer(out, cmd, seq, WOS_DBG_ENONE, 0);
        uint32_t total = w * h * 2u, off = get32(p), k = get16(p + 4);
        if (off > total) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        if (k > total - off) k = total - off;
        if (k > WOS_DBG_RESP_MAX) k = WOS_DBG_RESP_MAX;
        const uint8_t *src = (const uint8_t *)px + off;
        for (uint32_t i = 0; i < k; i++) o[i] = src[i];
        return answer(out, cmd, seq, WOS_DBG_OK, k);
    }
    case WOS_DBG_KEY: {
        if (len < 5u) return answer(out, cmd, seq, WOS_DBG_EARGS, 0);
        uint32_t code = get32(p), how = p[4];
        int ok;
        if (how == 2u) {
            ok = d->kq_w - d->kq_r + 2u <= WOS_DBG_KEYQ;
            if (ok) { key_put(d, code, 1u); key_put(d, code, 0u); }
        } else {
            ok = key_put(d, code, how ? 1u : 0u);
        }
        return answer(out, cmd, seq, ok ? WOS_DBG_OK : WOS_DBG_EFULL, 0);
    }
    default:
        return answer(out, cmd, seq, WOS_DBG_EBADCMD, 0);
    }
}
