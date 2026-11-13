/* A register-level model of the MUSB device controller plus a PC-side
 * driver, so os/usbdbg runs end to end on the build machine:
 *
 *   cc -shared -fPIC -DWOS_USB_TEST -Ios/usbdbg os/usbdbg/usbdbg_proto.c os/usbdbg/usbdbg_musb.c os/usbdbg/tests/musb_sim.c -o libmusbsim.so
 *
 * src/dumper/test_itel_debug.py loads it with ctypes and runs the real host
 * tool (itel_debug.py) against the real phone code (usbdbg_proto.c +
 * usbdbg_musb.c). The model follows the MUSB programming guide for the parts
 * the driver uses: CSR0 handshakes, indexed/flat endpoint registers, FIFOs,
 * read-to-clear interrupt status, double-buffered TX. It is not the silicon:
 * the phone test is still the real check. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "usbdbg.h"

#define MAXQ 64

typedef struct { uint8_t b[512]; uint32_t n; } Pkt;

static struct {
    uint8_t faddr, power, intrusb, intrusbe, index;
    uint16_t intrtx, intrrx, intrtxe, intrrxe;
    uint8_t flat[0x200];      /* 0x100.. endpoint regs and the rest */
    uint8_t misc[0x100];      /* FIFO size / address registers etc. */
    /* EP0 */
    uint8_t setup[8]; int setup_pending; uint32_t setup_rd;
    uint8_t ep0_in[512]; uint32_t ep0_in_n;
    int ep0_done, ep0_stalled, ep0_txpkt, status_due;
    /* EP6 OUT (PC -> phone) */
    Pkt outq[MAXQ]; uint32_t outq_r, outq_w; uint32_t out_rd;
    /* EP5 IN (phone -> PC) */
    uint8_t txfifo[512]; uint32_t txfifo_n;
    Pkt inq[MAXQ]; uint32_t inq_r, inq_w;
    int busy_reads;           /* TXPKTRDY reads that still show busy */
    int connected_seen;
    int hs;
    uint32_t now;
    uint32_t bad_access;
} M;

static WosDbg D;
static uint8_t test_mem[256];
static uint16_t screen[240 * 320];
static int usb_clk = 1;

int wos_usb_test_clocked(void) { return usb_clk; }
void sim_set_clocked(int c) { usb_clk = c; }

/* --------------------------------------------------------- register model */

static void status_step(int now);
static uint8_t *flat8(uint32_t o) { return &M.flat[o - 0x100u]; }
static uint16_t flat16(uint32_t o) { return (uint16_t)(M.flat[o - 0x100u] | M.flat[o - 0xffu] << 8); }

uint8_t wos_usb_test_rd8(uint32_t o) {
    if (!usb_clk) { M.bad_access++; return 0; }
    switch (o) {
    case 0x00: return M.faddr;
    case 0x01: return (uint8_t)(M.power | (M.hs ? 0x10 : 0));
    case 0x0a: { uint8_t v = M.intrusb; M.intrusb = 0; return v; }
    case 0x0b: return M.intrusbe;
    case 0x0e: return M.index;
    case 0x12:
        if (M.index != 0) { M.bad_access++; return 0; }
        return (uint8_t)((M.setup_pending ? 0x01 : 0) | (M.ep0_txpkt ? 0x02 : 0) | (M.ep0_stalled ? 0x04 : 0));
    case 0x18: return M.setup_pending ? 8 : 0;
    case 0x20: /* FIFO 0 */
        if (!M.setup_pending || M.setup_rd >= 8) { M.bad_access++; return 0; }
        return M.setup[M.setup_rd++];
    case 0x38: { /* FIFO 6 */
        Pkt *p = &M.outq[M.outq_r % MAXQ];
        if (M.outq_r == M.outq_w || M.out_rd >= p->n) { M.bad_access++; return 0; }
        return p->b[M.out_rd++];
    }
    }
    if (o >= 0x100 && o < 0x300) {
        if (o == 0x152) { /* EP5 TXCSRL */
            uint8_t v = *flat8(o);
            if (M.busy_reads > 0) { M.busy_reads--; return v | 0x01; }
            return v & (uint8_t)~0x01;
        }
        if (o == 0x166) /* EP6 RXCSRL */
            return (uint8_t)((*flat8(o) & ~0x01) | (M.outq_r != M.outq_w ? 0x01 : 0));
        if (o == 0x168) return M.outq_r != M.outq_w ? (uint8_t)M.outq[M.outq_r % MAXQ].n : 0;
        if (o == 0x169) return M.outq_r != M.outq_w ? (uint8_t)(M.outq[M.outq_r % MAXQ].n >> 8) : 0;
        return *flat8(o);
    }
    if (o < 0x100) return M.misc[o];
    M.bad_access++;
    return 0;
}

uint16_t wos_usb_test_rd16(uint32_t o) {
    if (!usb_clk) { M.bad_access++; return 0; }
    switch (o) {
    case 0x02: { uint16_t v = M.intrtx; M.intrtx = 0; status_step(0); return v; }
    case 0x04: { uint16_t v = M.intrrx; M.intrrx = 0; return v; }
    case 0x06: return M.intrtxe;
    case 0x08: return M.intrrxe;
    }
    if (o >= 0x100 && o < 0x300) {
        if (o == 0x168) return M.outq_r != M.outq_w ? (uint16_t)M.outq[M.outq_r % MAXQ].n : 0;
        return flat16(o);
    }
    if (o < 0x100) return (uint16_t)(M.misc[o] | M.misc[o + 1] << 8);
    M.bad_access++;
    return 0;
}

/* The PC runs the status stage a little later, not inside the register
 * write: after a few more INTRTX reads or the next tick. */
static void ep0_finish(void) { M.status_due = 3; }
static void status_step(int now) {
    if (!M.status_due) return;
    if (now || --M.status_due == 0) { M.status_due = 0; M.ep0_done = 1; M.intrtx |= 1; }
}

void wos_usb_test_wr8(uint32_t o, uint8_t v) {
    if (!usb_clk) { M.bad_access++; return; }
    switch (o) {
    case 0x00:
        if (M.setup_pending || (v && !M.ep0_done)) { M.bad_access++; fprintf(stderr, "FADDR before status stage\n"); } /* address before the status stage */
        M.faddr = v; return;
    case 0x01:
        M.power = v & (uint8_t)~0x10;
        if (v & 0x40) M.connected_seen = 1;
        return;
    case 0x0b: M.intrusbe = v; return;
    case 0x0e: M.index = v; return;
    case 0x12:
        if (M.index != 0) { M.bad_access++; return; }
        if (v & 0x04) { M.ep0_stalled = 0; }
        if (v == 0) { M.ep0_stalled = 0; return; }
        if (v & 0x80) return; /* serviced setupend */
        if (v & 0x40) { M.setup_pending = 0; M.setup_rd = 0; }
        if (v & 0x20) { M.ep0_stalled = 1; M.ep0_done = 1; return; }
        if (v & 0x02) { M.ep0_txpkt = 0; if (v & 0x08) ep0_finish(); return; }
        if (v & 0x08) ep0_finish();
        return;
    case 0x20:
        if (M.ep0_in_n < sizeof M.ep0_in) M.ep0_in[M.ep0_in_n++] = v; else M.bad_access++;
        return;
    case 0x34: /* FIFO 5 */
        if (M.txfifo_n < sizeof M.txfifo) M.txfifo[M.txfifo_n++] = v; else M.bad_access++;
        return;
    }
    if (o >= 0x100 && o < 0x300) {
        if (o == 0x152) { /* EP5 TXCSRL */
            if (v & 0x08) { M.txfifo_n = 0; }
            if (v & 0x01) {
                Pkt *p = &M.inq[M.inq_w % MAXQ];
                memcpy(p->b, M.txfifo, M.txfifo_n);
                p->n = M.txfifo_n;
                M.inq_w++;
                M.txfifo_n = 0;
                M.busy_reads = (M.inq_w % 3 == 0) ? 1 : 0; /* sometimes both buffers are full */
            }
            *flat8(o) = v & (uint8_t)~(0x01 | 0x08 | 0x40);
            return;
        }
        if (o == 0x166) { /* EP6 RXCSRL */
            if (!(v & 0x01) && M.outq_r != M.outq_w && !(v & 0x10)) {
                Pkt *p = &M.outq[M.outq_r % MAXQ];
                if (M.out_rd != p->n) M.bad_access++; /* cleared before reading it all */
                M.outq_r++;
                M.out_rd = 0;
                M.intrrx |= 1u << 6;
            }
            *flat8(o) = v & (uint8_t)~(0x01 | 0x10 | 0x80);
            return;
        }
        *flat8(o) = v;
        return;
    }
    if (o < 0x100) { M.misc[o] = v; return; }
    M.bad_access++;
}

void wos_usb_test_wr16(uint32_t o, uint16_t v) {
    if (!usb_clk) { M.bad_access++; return; }
    switch (o) {
    case 0x06: M.intrtxe = v; return;
    case 0x08: M.intrrxe = v; return;
    }
    if (o >= 0x100 && o < 0x300) { M.flat[o - 0x100] = (uint8_t)v; M.flat[o - 0xff] = (uint8_t)(v >> 8); return; }
    if (o < 0x100) { M.misc[o] = (uint8_t)v; M.misc[o + 1] = (uint8_t)(v >> 8); return; }
    M.bad_access++;
}

/* ------------------------------------------------------------ port layer */

size_t wos_dbg_port_stats(WosDbg *d, char *buf, size_t cap) {
    (void)d;
    return wos_dbg_format(buf, cap, "sim.now %u\nsim.bad_access %u\n", M.now, M.bad_access);
}
size_t wos_dbg_port_census(WosDbg *d, char *buf, size_t cap) {
    (void)d;
    return wos_dbg_format(buf, cap, "signals 3, kinds 1\ncode  from count\n0e14  01   3\n");
}
const uint16_t *wos_dbg_port_screen(WosDbg *d, uint32_t *w, uint32_t *h) {
    (void)d; *w = 240; *h = 320; return screen;
}
#define TEST_ADDR 0x80001000u
uintptr_t wos_dbg_test_ptr(uint32_t a) { return (uintptr_t)test_mem + (a - TEST_ADDR); }
int wos_dbg_port_addr_ok(WosDbg *d, uint32_t a, uint32_t n, int write) {
    (void)d; (void)write;
    return a >= TEST_ADDR && (uint64_t)a + n <= (uint64_t)TEST_ADDR + sizeof test_mem;
}
const char *wos_dbg_port_build(WosDbg *d) { (void)d; return "sim"; }
uint32_t wos_dbg_port_now(WosDbg *d) { (void)d; return M.now; }

/* ------------------------------------------------------------- PC side */

static int vbus = 1;
static void (*poll_hook)(uint32_t now, int vbus);
static int devctl_dead; /* 1: DEVCTL never shows VBUS (unverified on the phone) */
void sim_devctl_dead(int v) { devctl_dead = v; }

void sim_tick(uint32_t ms) {
    status_step(1);
    M.now += ms;
    /* AUTO: the driver finds the cable in DEVCTL, as on the phone */
    M.misc[0x60] = (vbus && !devctl_dead) ? 0x18 : 0x00;
    if (poll_hook) poll_hook(M.now, WOS_USB_VBUS_AUTO);
    else wos_usb_poll(&D, M.now, WOS_USB_VBUS_AUTO);
}

/* src/re/usbdbg_emu.py: run the phone's compiled ARM code (under unicorn)
 * instead of the natively built driver; this model stays the hardware. */
void sim_set_poll_hook(void (*f)(uint32_t, int)) { poll_hook = f; }

void sim_set_vbus(int v) { vbus = v; }

uint32_t sim_test_mem(void) { return TEST_ADDR; }
uint8_t *sim_test_mem_ptr(void) { return test_mem; }
uint32_t sim_bad_access(void) { return M.bad_access; }
uint32_t sim_state(void) { return D.usb.state; }
uint32_t sim_faddr(void) { return M.faddr; }
uint32_t sim_steals(void) { return D.usb.steals; }
uint32_t sim_takes(void) { return D.usb.takes; }
uint32_t sim_intr_enables(void) { return M.intrusbe | M.intrtxe | M.intrrxe; }
uint32_t sim_maxp(void) { return D.usb.maxp; }
uint32_t sim_gave_up(void) { return D.usb.gave_up; }

void sim_init(int hs) {
    memset(&M, 0, sizeof M);
    M.hs = hs;
    /* as stock might leave it: interrupts on, connected, an address */
    M.power = 0x60; M.faddr = 5; M.intrusbe = 0x07; M.intrtxe = 0x21; M.intrrxe = 0x40;
    wos_dbg_init(&D);
    for (int i = 0; i < 240 * 320; i++) screen[i] = (uint16_t)(i * 7u);
    for (unsigned i = 0; i < sizeof test_mem; i++) test_mem[i] = (uint8_t)i;
    vbus = 1;
    usb_clk = 1;
    devctl_dead = 0;
}

void sim_bus_reset(void) {
    M.intrusb |= 0x04;
    M.faddr = 0;
}

void sim_steal(void) { M.intrusbe = 0x07; } /* the stock USB service re-arms its ISR */

void sim_log(const char *s) { wos_dbg_write(&D, M.now, s, strlen(s)); }

int sim_take_key(uint32_t *code, int *down) { return wos_dbg_key_take(&D, code, down); }

/* One control transfer. Returns the IN data length, 0 for no data, -1 on a
 * stall, -2 on a timeout. */
int sim_control(const uint8_t *setup, uint8_t *in, int cap) {
    memcpy(M.setup, setup, 8);
    M.setup_rd = 0;
    M.setup_pending = 1;
    M.intrtx |= 1;  /* real MUSB latches the EP0 bit on SETUP arrival too */
    M.ep0_in_n = 0;
    M.ep0_done = 0;
    M.ep0_stalled = 0;
    for (int i = 0; i < 50 && !M.ep0_done; i++) sim_tick(1);
    if (!M.ep0_done) return -2;
    if (M.ep0_stalled) { M.ep0_stalled = 0; return -1; }
    int n = (int)M.ep0_in_n;
    if (n > cap) n = cap;
    memcpy(in, M.ep0_in, (size_t)n);
    return n;
}

int sim_bulk_out(const uint8_t *p, int n) {
    uint32_t maxp = M.hs ? 512u : 64u; /* what the device picks after the bus reset */
    int off = 0;
    do {
        Pkt *q = &M.outq[M.outq_w % MAXQ];
        int k = n - off;
        if ((uint32_t)k > maxp) k = (int)maxp;
        memcpy(q->b, p + off, (size_t)k);
        q->n = (uint32_t)k;
        M.outq_w++;
        off += k;
        if ((uint32_t)k < maxp) break;
        if (off == n) { /* exact multiple: host sends no ZLP for OUT here; done */ break; }
    } while (off < n);
    return n;
}

/* Read one IN transfer: packets until a short one. -2 on timeout. */
int sim_bulk_in(uint8_t *buf, int cap, int max_ms) {
    uint32_t maxp = M.hs ? 512u : 64u;
    int n = 0;
    for (int t = 0; t < max_ms; t++) {
        while (M.inq_r != M.inq_w) {
            Pkt *p = &M.inq[M.inq_r++ % MAXQ];
            if (n + (int)p->n > cap) return -3;
            memcpy(buf + n, p->b, p->n);
            n += (int)p->n;
            if (p->n < maxp) return n;
        }
        sim_tick(1);
    }
    return -2;
}

uint32_t sim_connected_seen(void) { return (uint32_t)M.connected_seen; }
