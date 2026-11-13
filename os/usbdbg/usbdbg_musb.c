/* WeaverOS USB debug link: the UMS9117 USB controller, polled, PIO only.
 *
 * The controller is a Mentor MUSB core at 0x20200000 behind Unisoc's own DMA
 * (0x20201be0 + channel * 32). fpdoom's ums9117/usbio.c drives it after the
 * boot ROM has enumerated, through that DMA. Here:
 *
 *   - no interrupts: INTRUSBE/INTRTXE/INTRRXE stay 0, so the core never raises
 *     its IRQ line and the stock kernel's USB ISR (hosted build) never runs
 *     for us. Status is read by polling the CSR registers;
 *   - no DMA: DMAREQENAB is cleared on every endpoint, packets go through the
 *     endpoint FIFOs byte by byte (enough for a debug link, ~1 MB/s);
 *   - we take the controller over: soft-disconnect (POWER.SOFTCONN = 0) for
 *     300 ms so the PC forgets the stock device (mass storage, 1782:4d01),
 *     then reconnect as "WeaverOS USB debug" 1782:4d57, one vendor interface
 *     with bulk IN 0x85 and bulk OUT 0x06 (the endpoints and FIFO layout of
 *     fpdoom's usbio.c, which the ROM loader also uses);
 *   - every 500 ms we check nobody else re-enabled interrupts or dropped us
 *     off the bus (the stock USB service could, when the cable is re-plugged).
 *     If so: count a steal and take the controller again.
 *
 * Register offsets are the standard MUSB ones (Linux drivers/usb/musb):
 * FADDR 0x00, POWER 0x01, INTRTX 0x02, INTRRX 0x04, INTRTXE 0x06,
 * INTRRXE 0x08, INTRUSB 0x0a, INTRUSBE 0x0b, INDEX 0x0e, CSR0 0x12,
 * COUNT0 0x18, FIFO n 0x20 + 4n, TXFIFOSZ 0x62, RXFIFOSZ 0x63,
 * TXFIFOADD 0x64, RXFIFOADD 0x66, flat endpoint n registers 0x100 + 16n
 * (TXMAXP +0, TXCSR +2, RXMAXP +4, RXCSR +6, RXCOUNT +8). */
#include "usbdbg.h"

#ifdef WOS_USB_TEST
uint8_t wos_usb_test_rd8(uint32_t off);
uint16_t wos_usb_test_rd16(uint32_t off);
void wos_usb_test_wr8(uint32_t off, uint8_t v);
void wos_usb_test_wr16(uint32_t off, uint16_t v);
int wos_usb_test_clocked(void);
#define rd8 wos_usb_test_rd8
#define rd16 wos_usb_test_rd16
#define wr8 wos_usb_test_wr8
#define wr16 wos_usb_test_wr16
#define usb_clocked wos_usb_test_clocked
#else
#define USB_BASE   0x20200000u
#define AHB_EB     (*(volatile uint32_t *)0x20e00000u)
#define AHB_EB_USB 0x10u /* bit 4: cleared by stock sub_80f40e82 -> sub_80f4f082(0) on unplug */
static inline int usb_clocked(void) { return (AHB_EB & AHB_EB_USB) != 0; }
static inline uint8_t rd8(uint32_t o) { return *(volatile uint8_t *)(uintptr_t)(USB_BASE + o); }
static inline uint16_t rd16(uint32_t o) { return *(volatile uint16_t *)(uintptr_t)(USB_BASE + o); }
static inline void wr8(uint32_t o, uint8_t v) { *(volatile uint8_t *)(uintptr_t)(USB_BASE + o) = v; }
static inline void wr16(uint32_t o, uint16_t v) { *(volatile uint16_t *)(uintptr_t)(USB_BASE + o) = v; }
#endif

#define FADDR     0x00u
#define POWER     0x01u
#define INTRTX    0x02u
#define INTRRX    0x04u
#define INTRTXE   0x06u
#define INTRRXE   0x08u
#define INTRUSB   0x0au
#define INTRUSBE  0x0bu
#define INDEX     0x0eu
#define DEVCTL    0x60u
#define DEVCTL_VBUS 0x18u   /* 11 = above VBusValid */
#define CSR0      0x12u
#define COUNT0    0x18u
#define FIFO(n)   (0x20u + 4u * (n))
#define TXFIFOSZ  0x62u
#define RXFIFOSZ  0x63u
#define TXFIFOADD 0x64u
#define RXFIFOADD 0x66u
#define EP(n)     (0x100u + 0x10u * (n))
#define TXMAXP(n) (EP(n) + 0u)
#define TXCSRL(n) (EP(n) + 2u)
#define TXCSRH(n) (EP(n) + 3u)
#define RXMAXP(n) (EP(n) + 4u)
#define RXCSRL(n) (EP(n) + 6u)
#define RXCSRH(n) (EP(n) + 7u)
#define RXCOUNT(n) (EP(n) + 8u)

#define POWER_HSMODE   0x10u
#define POWER_HSENAB   0x20u
#define POWER_SOFTCONN 0x40u
#define INTRUSB_RESET  0x04u

#define CSR0_RXPKTRDY     0x01u
#define CSR0_TXPKTRDY     0x02u
#define CSR0_SENTSTALL    0x04u
#define CSR0_DATAEND      0x08u
#define CSR0_SETUPEND     0x10u
#define CSR0_SENDSTALL    0x20u
#define CSR0_SVDRXPKTRDY  0x40u
#define CSR0_SVDSETUPEND  0x80u

#define TXL_TXPKTRDY   0x01u
#define TXL_UNDERRUN   0x04u
#define TXL_FLUSH      0x08u
#define TXL_SENTSTALL  0x20u
#define TXL_CLRTOG     0x40u
#define TXH_MODE_TX    0x20u
#define TXH_DMA_BITS   0x94u /* AUTOSET | DMAREQENAB | DMAREQMODE */
#define RXL_RXPKTRDY   0x01u
#define RXL_FLUSH      0x10u
#define RXL_CLRTOG     0x80u
#define RXH_DMA_BITS   0xa8u /* AUTOCLEAR | DMAREQENAB | DMAREQMODE */

#define EP_IN   5u   /* bulk IN 0x85 */
#define EP_OUT  6u   /* bulk OUT 0x06 */
#define DISCONNECT_MS 300u
#define SETTLE_MS     4000u /* cable in this long before we take the port: stock's plug-in handling first */
#define MAX_STEALS    4u    /* then leave the port to stock until the cable is re-plugged */
#define CHECK_MS      500u
#define TX_STALL_MS   3000u
#define TX_BURST      16u   /* packets per poll */
#define SPIN          20000u   /* register reads: ~2 ms */

/* Descriptors: read-only data, so fine in the UserImg blob. */
static const uint8_t dev_desc[18] = {
    18, 1, 0x00, 0x02, 0xff, 0x00, 0x00, 64,
    0x82, 0x17, 0x57, 0x4d, 0x00, 0x01, 1, 2,
    0, 1,
};
/* Config + one vendor interface + bulk IN 0x85 + bulk OUT 0x06. The packet
 * sizes (bytes 22-23, 29-30) are patched for full speed. */
static const uint8_t cfg_desc[32] = {
    9, 2, 32, 0, 1, 1, 0, 0xc0, 0x32,
    9, 4, 0, 0, 2, 0xff, 0x57, 0x44, 2,
    7, 5, 0x80 | EP_IN, 2, 0x00, 0x02, 0,
    7, 5, EP_OUT, 2, 0x00, 0x02, 0,
};
static const uint8_t str0[4] = { 4, 3, 0x09, 0x04 };
static const char str1[] = "WeaverOS";
static const char str2[] = "WeaverOS USB debug";

static void set_state(WosUsb *u, uint32_t s, uint32_t now) {
    u->state = s;
    u->t_state = now ? now : 1u;
}

/* ------------------------------------------------------------- take over */

static void take(WosDbg *d, uint32_t now) {
    WosUsb *u = &d->usb;
    if (!u->takes) {
        u->power0 = rd8(POWER);
        u->faddr0 = rd8(FADDR);
        u->intrusbe0 = rd8(INTRUSBE);
        u->intrtxe0 = rd16(INTRTXE);
        u->intrrxe0 = rd16(INTRRXE);
        u->devctl0 = rd8(DEVCTL);
    }
    u->takes++;
    u->save_power = rd8(POWER);
    u->save_usbe = rd8(INTRUSBE);
    u->save_txe = rd16(INTRTXE);
    u->save_rxe = rd16(INTRRXE);
    wos_dbg_printf_raw(d, now, "usb: take %u power %x faddr %x devctl %x irqe %x/%x/%x",
        u->takes, rd8(POWER), rd8(FADDR), rd8(DEVCTL), rd8(INTRUSBE), rd16(INTRTXE), rd16(INTRRXE));
    /* Interrupts off first, so the stock ISR is not entered half-way. */
    wr8(INTRUSBE, 0);
    wr16(INTRTXE, 0);
    wr16(INTRRXE, 0);
    (void)rd8(INTRUSB);
    (void)rd16(INTRTX);
    (void)rd16(INTRRX);
    /* No endpoint may request DMA: stock's transfers stop here. */
    for (uint32_t ep = 1; ep < 16u; ep++) {
        wr8(TXCSRH(ep), (uint8_t)(rd8(TXCSRH(ep)) & ~TXH_DMA_BITS));
        wr8(RXCSRH(ep), (uint8_t)(rd8(RXCSRH(ep)) & ~RXH_DMA_BITS));
    }
    wr8(POWER, (uint8_t)(rd8(POWER) & ~POWER_SOFTCONN));
    u->rx_n = 0;
    u->tx_n = u->tx_pos = u->tx_zlp = 0;
    u->addr_pending = 0;
    set_state(u, WOS_USB_DISCONNECT, now);
}

static void attach(WosUsb *u, uint32_t now) {
    wr8(FADDR, 0);
    wr8(INDEX, 0);
    wr8(POWER, (uint8_t)(POWER_SOFTCONN | POWER_HSENAB));
    u->t_check = now;
    set_state(u, WOS_USB_ATTACHED, now);
}

/* Give the port back to stock: its interrupt enables and its POWER
 * connect bits as they were at our last take, but only if nobody (stock)
 * has set them up again since. Stock then sees a bus reset from the PC and
 * enumerates as itself. */
static void release(WosDbg *d, uint32_t now, const char *why) {
    WosUsb *u = &d->usb;
    if (u->state == WOS_USB_OFF) return;
    if (usb_clocked() && !rd8(INTRUSBE) && !rd16(INTRTXE) && !rd16(INTRRXE)) {
        (void)rd8(INTRUSB);
        (void)rd16(INTRTX);
        (void)rd16(INTRRX);
        wr8(FADDR, 0);
        wr16(INTRTXE, u->save_txe);
        wr16(INTRRXE, u->save_rxe);
        wr8(INTRUSBE, u->save_usbe);
        wr8(POWER, (uint8_t)((rd8(POWER) & ~(POWER_SOFTCONN | POWER_HSENAB)) |
                             (u->save_power & (POWER_SOFTCONN | POWER_HSENAB))));
    }
    u->state = WOS_USB_OFF;
    wos_dbg_printf_raw(d, now, "usb: port handed back to stock (%s)", why);
}

void wos_usb_stop(WosDbg *d) {
    if (!d || d->magic != WOS_DBG_MAGIC) return;
    release(d, wos_dbg_port_now(d), "stop");
}

/* --------------------------------------------------------------- EP0 */

static void ep0_send(WosUsb *u, const uint8_t *p, uint32_t n, uint32_t want) {
    (void)u;
    if (n > want) n = want;
    if (n > 64u) n = 64u; /* every descriptor here fits one packet */
    wr8(CSR0, CSR0_SVDRXPKTRDY);
    for (uint32_t i = 0; i < n; i++) wr8(FIFO(0), p[i]);
    wr8(CSR0, CSR0_TXPKTRDY | CSR0_DATAEND);
}

static void ep0_ack(void) { wr8(CSR0, CSR0_SVDRXPKTRDY | CSR0_DATAEND); }

static void ep0_stall(WosUsb *u) {
    u->stalls++;
    wr8(CSR0, CSR0_SVDRXPKTRDY | CSR0_SENDSTALL);
}

static void ep0_string(WosUsb *u, const char *s, uint32_t want) {
    uint8_t b[64];
    uint32_t n = 0;
    while (s[n] && 2u + 2u * (n + 1u) <= sizeof b) n++;
    b[0] = (uint8_t)(2u + 2u * n);
    b[1] = 3;
    for (uint32_t i = 0; i < n; i++) { b[2 + 2 * i] = (uint8_t)s[i]; b[3 + 2 * i] = 0; }
    ep0_send(u, b, b[0], want);
}

static void ep_config(WosUsb *u) {
    uint32_t n = u->maxp;
    /* FIFO layout of fpdoom's usbio.c: 2 x 1 KB double-buffered each. */
    wr8(INDEX, EP_IN);
    wr8(TXFIFOSZ, 0x17);
    wr16(TXFIFOADD, 0x108);
    wr8(INDEX, EP_OUT);
    wr8(RXFIFOSZ, 0x17);
    wr16(RXFIFOADD, 8);
    wr8(INDEX, 0);
    wr16(TXMAXP(EP_IN), (uint16_t)n);
    wr8(TXCSRH(EP_IN), TXH_MODE_TX);
    wr8(TXCSRL(EP_IN), TXL_CLRTOG | TXL_FLUSH);
    wr8(TXCSRL(EP_IN), TXL_FLUSH); /* second buffer of the pair */
    wr16(RXMAXP(EP_OUT), (uint16_t)n);
    wr8(RXCSRH(EP_OUT), 0);
    wr8(RXCSRL(EP_OUT), RXL_CLRTOG | RXL_FLUSH);
    wr8(RXCSRL(EP_OUT), RXL_FLUSH);
    u->rx_n = 0;
    u->tx_n = u->tx_pos = u->tx_zlp = 0;
}

/* The status stage of SET_ADDRESS must finish before FADDR changes; the PC
 * waits 2 ms before using the new address. */
static void set_address(WosUsb *u, uint32_t addr) {
    /* INTRTX bit 0 was already set by this SETUP (status bits latch even with
     * the interrupt disabled): clear it, or FADDR changes before the status
     * stage and the PC loses us. */
    (void)rd16(INTRTX);
    ep0_ack();
    uint32_t i = 0;
    while (!(rd16(INTRTX) & 1u) && ++i < SPIN) {}
    if (i >= SPIN) u->ep0_timeouts++;
    wr8(FADDR, (uint8_t)addr);
}

static void setup(WosDbg *d, uint32_t now, const uint8_t *s) {
    WosUsb *u = &d->usb;
    uint32_t rt = s[0], req = s[1], val = s[2] | (uint32_t)s[3] << 8;
    uint32_t idx = s[4] | (uint32_t)s[5] << 8, want = s[6] | (uint32_t)s[7] << 8;
    u->setups++;
    if ((rt & 0x60u) != 0) {               /* class / vendor: none */
        if (want == 0 && !(rt & 0x80u)) ep0_ack(); else ep0_stall(u);
        return;
    }
    switch (req) {
    case 6: /* GET_DESCRIPTOR */
        if ((val >> 8) == 1u) { ep0_send(u, dev_desc, sizeof dev_desc, want); return; }
        if ((val >> 8) == 2u) {
            uint8_t c[32];
            for (uint32_t i = 0; i < sizeof c; i++) c[i] = cfg_desc[i];
            c[22] = (uint8_t)u->maxp; c[23] = (uint8_t)(u->maxp >> 8);
            c[29] = (uint8_t)u->maxp; c[30] = (uint8_t)(u->maxp >> 8);
            ep0_send(u, c, sizeof c, want);
            return;
        }
        if ((val >> 8) == 3u) {
            uint32_t i = val & 0xffu;
            if (i == 0) { ep0_send(u, str0, sizeof str0, want); return; }
            if (i == 1) { ep0_string(u, str1, want); return; }
            if (i == 2) { ep0_string(u, str2, want); return; }
        }
        ep0_stall(u); /* device qualifier, other speed, ... */
        return;
    case 5: /* SET_ADDRESS */
        set_address(u, val & 0x7fu);
        return;
    case 9: /* SET_CONFIGURATION */
        if (val == 1u) {
            ep_config(u);
            ep0_ack();
            if (u->state < WOS_USB_READY) {
                set_state(u, WOS_USB_READY, now);
                wos_dbg_printf_raw(d, now, "usb: configured by the PC (%u-byte packets)", u->maxp);
            }
        } else if (val == 0u) {
            ep0_ack();
            set_state(u, WOS_USB_ATTACHED, now);
        } else ep0_stall(u);
        return;
    case 8: { /* GET_CONFIGURATION */
        uint8_t c = u->state >= WOS_USB_READY ? 1u : 0u;
        ep0_send(u, &c, 1, want);
        return;
    }
    case 0: { /* GET_STATUS */
        static const uint8_t z[2] = { 0, 0 };
        ep0_send(u, z, 2, want);
        return;
    }
    case 10: { /* GET_INTERFACE */
        static const uint8_t z[1] = { 0 };
        ep0_send(u, z, 1, want);
        return;
    }
    case 1: /* CLEAR_FEATURE: endpoint halt -> reset its data toggle */
        if ((rt & 0x1fu) == 2u && val == 0u) {
            /* read-modify-write: a blind write would clear RXPKTRDY and drop
             * a packet that already arrived */
            if ((idx & 0x7fu) == EP_IN)
                wr8(TXCSRL(EP_IN), (uint8_t)((rd8(TXCSRL(EP_IN)) & ~TXL_TXPKTRDY) | TXL_CLRTOG));
            if ((idx & 0x7fu) == EP_OUT)
                wr8(RXCSRL(EP_OUT), (uint8_t)(rd8(RXCSRL(EP_OUT)) | RXL_CLRTOG));
        }
        ep0_ack();
        return;
    case 3:  /* SET_FEATURE */
    case 11: /* SET_INTERFACE */
        ep0_ack();
        return;
    default:
        ep0_stall(u);
        return;
    }
}

static void ep0_poll(WosDbg *d, uint32_t now) {
    WosUsb *u = &d->usb;
    wr8(INDEX, 0);
    uint32_t csr = rd8(CSR0);
    if (csr & CSR0_SENTSTALL) wr8(CSR0, 0);
    if (csr & CSR0_SETUPEND) wr8(CSR0, CSR0_SVDSETUPEND);
    if (!(csr & CSR0_RXPKTRDY)) return;
    uint32_t n = rd8(COUNT0);
    uint8_t s[8];
    for (uint32_t i = 0; i < n; i++) {
        uint8_t b = rd8(FIFO(0));
        if (i < 8u) s[i] = b;
    }
    if (n != 8u) { ep0_stall(u); return; }
    setup(d, now, s);
}

/* ------------------------------------------------------------ bulk */

static void bulk_rx(WosDbg *d, uint32_t now) {
    WosUsb *u = &d->usb;
    if (u->tx_n) return;                      /* answer first; the PC gets NAKs */
    uint32_t csr = rd8(RXCSRL(EP_OUT));
    if (!(csr & RXL_RXPKTRDY)) return;
    uint32_t n = rd16(RXCOUNT(EP_OUT)) & 0x1fffu;
    u->rx_pkts++;
    for (uint32_t i = 0; i < n; i++) {
        uint8_t b = rd8(FIFO(EP_OUT));
        if (u->rx_n < sizeof u->rx) u->rx[u->rx_n] = b;
        u->rx_n++;
    }
    wr8(RXCSRL(EP_OUT), 0);                   /* RXPKTRDY off: next packet */
    if (u->rx_n < WOS_DBG_HDR) {
        if (n < u->maxp) { u->bad_reqs++; u->rx_n = 0; }
        return;
    }
    uint32_t len = u->rx[4] | (uint32_t)u->rx[5] << 8;
    if (u->rx[0] != 'W' || u->rx[1] != 'D' || len > WOS_DBG_REQ_MAX || u->rx_n > WOS_DBG_HDR + len) {
        u->bad_reqs++;
        u->rx_n = 0;
        return;
    }
    if (u->rx_n < WOS_DBG_HDR + len) {
        if (n < u->maxp) { u->bad_reqs++; u->rx_n = 0; } /* short packet: transfer ended early */
        return;
    }
    u->reqs++;
    u->tx_n = (uint32_t)wos_dbg_handle(d, u->rx, u->rx_n, u->tx, sizeof u->tx);
    u->tx_pos = 0;
    u->tx_zlp = 0;
    u->rx_n = 0;
    u->t_tx = now;
    if (u->state == WOS_USB_READY) set_state(u, WOS_USB_TALKING, now);
}

static void bulk_tx(WosDbg *d, uint32_t now) {
    WosUsb *u = &d->usb;
    if (!u->tx_n) return;
    for (uint32_t k = 0; k < TX_BURST; k++) {
        uint32_t csr = rd8(TXCSRL(EP_IN));
        if (csr & TXL_UNDERRUN) wr8(TXCSRL(EP_IN), 0);
        if (csr & TXL_TXPKTRDY) break;        /* both buffers full: next poll */
        if (u->tx_pos >= u->tx_n && !u->tx_zlp) break;
        uint32_t n = u->tx_n - u->tx_pos;
        if (n > u->maxp) n = u->maxp;
        for (uint32_t i = 0; i < n; i++) wr8(FIFO(EP_IN), u->tx[u->tx_pos + i]);
        wr8(TXCSRL(EP_IN), TXL_TXPKTRDY);
        u->tx_pkts++;
        u->tx_pos += n;
        u->t_tx = now;
        /* A transfer that ends on a full packet needs a zero-length one. */
        u->tx_zlp = (n == u->maxp && u->tx_pos >= u->tx_n && !u->tx_zlp && n) ? 1u : 0u;
        if (u->tx_pos >= u->tx_n && !u->tx_zlp) { u->tx_n = u->tx_pos = 0; break; }
    }
    /* The PC stopped reading (tool killed): drop the answer. */
    if (u->tx_n && now - u->t_tx > TX_STALL_MS) {
        u->tx_timeouts++;
        wr8(TXCSRL(EP_IN), TXL_FLUSH);
        wr8(TXCSRL(EP_IN), TXL_FLUSH);
        u->tx_n = u->tx_pos = u->tx_zlp = 0;
    }
}

/* ------------------------------------------------------------- poll */

/* 0 = still ours, else why not (bits, see WosUsb.last_reason). */
static uint32_t lost_why(WosUsb *u) {
    uint32_t r = 0;
    if (rd8(INTRUSBE) || rd16(INTRTXE) || rd16(INTRRXE)) r |= 1u;
    if (!(rd8(POWER) & POWER_SOFTCONN)) r |= 2u;
    if (u->state >= WOS_USB_READY && rd16(TXMAXP(EP_IN)) != u->maxp) r |= 4u;
    if (u->state >= WOS_USB_READY && (rd8(TXCSRH(EP_IN)) & TXH_DMA_BITS)) r |= 8u;
    return r;
}

/* Is a cable in? The caller's answer, or (AUTO) the controller's: VBUS above
 * VBusValid in DEVCTL, or stock has been given an address by a PC. */
static int cable(WosUsb *u, int vbus) {
    if (vbus != WOS_USB_VBUS_AUTO) return vbus != 0;
    if ((u->devctl & DEVCTL_VBUS) == DEVCTL_VBUS) { u->vbus_seen = 1; return 1; }
    if (u->state != WOS_USB_OFF) {
        /* We hold the port. If DEVCTL never showed VBUS on this core we
         * cannot see the cable go: keep it (a stuck link beats flapping). */
        if (!u->vbus_seen) return 1;
        return (u->devctl & DEVCTL_VBUS) != 0;
    }
    return rd8(FADDR) != 0 && (rd8(POWER) & POWER_SOFTCONN); /* stock enumerated */
}

void wos_usb_poll(WosDbg *d, uint32_t now, int vbus) {
    if (!d || d->magic != WOS_DBG_MAGIC || !d->enabled) return;
    WosUsb *u = &d->usb;
    u->polls++;
    /* Stock MOCOR gates the MUSB AHB clock (0x20e00000 bit 4 = 0x10) when the
     * cable is unplugged (sub_80f40e82 -> sub_80f4f082(0)). Any read of
     * 0x20200000.. while that bit is clear causes a synchronous data abort. */
    if (!usb_clocked()) {
        u->devctl = 0;
        if (u->t_cable || u->state != WOS_USB_OFF) {
            wos_dbg_printf_raw(d, now, "usb: ahb clock gated (unplugged)");
            release(d, now, "ahb clock gated");
            u->t_cable = 0;
            u->t_nocable = 0;
            u->steals_now = 0;
            u->gave_up = 0;
            u->t_retry = 0;
        }
        return;
    }
    u->devctl = rd8(DEVCTL);
    if (!cable(u, vbus)) {
        /* Debounce: one second without the cable before we believe it. */
        if (!u->t_nocable) u->t_nocable = now ? now : 1u;
        if (u->state != WOS_USB_OFF && now - u->t_nocable < 1000u) goto run;
        if (u->t_cable) {
            wos_dbg_printf_raw(d, now, "usb: cable out (devctl %x)", u->devctl);
            release(d, now, "cable out");
            u->t_cable = 0;
        }
        /* Only a cable-out we can trust (VBUS seen, or the caller knows)
         * clears the back-off: otherwise stock re-enumerating would. */
        if (vbus != WOS_USB_VBUS_AUTO || u->vbus_seen) {
            u->steals_now = 0;
            u->gave_up = 0;
            u->t_retry = 0;
        }
        return;
    }
    u->t_nocable = 0;
    if (!u->t_cable) {
        u->t_cable = now ? now : 1u;
        wos_dbg_printf_raw(d, now, "usb: cable in (devctl %x power %x faddr %x)", u->devctl, rd8(POWER), rd8(FADDR));
    }
    if (u->state == WOS_USB_OFF) {
        if (u->gave_up) return;
        if (now - u->t_cable < SETTLE_MS) return;
        if (u->t_retry && (int32_t)(now - u->t_retry) < 0) return;
        take(d, now);
        return;
    }
run:
    if (u->state == WOS_USB_DISCONNECT) {
        if (now - u->t_state >= DISCONNECT_MS) attach(u, now);
        return;
    }
    if (now - u->t_check >= CHECK_MS) {
        u->t_check = now;
        uint32_t why = lost_why(u);
        if (why) {
            /* Somebody else (the stock USB service) wants the port. Do not
             * fight: back off 2, 4, 8, 16 s, then leave it to stock until the
             * cable is re-plugged. Fighting is what disconnected the phone
             * over and over. */
            u->steals++;
            u->steals_now++;
            u->last_reason = why;
            wos_dbg_printf_raw(d, now, "usb: lost the port (why %x power %x irqe %x/%x/%x), steal %u",
                why, rd8(POWER), rd8(INTRUSBE), rd16(INTRTXE), rd16(INTRRXE), u->steals_now);
            if (u->steals_now >= MAX_STEALS) {
                u->gave_up = 1;
                release(d, now, "gave up after 4 steals, until the cable is re-plugged");
            } else {
                u->state = WOS_USB_OFF;
                u->t_retry = now + (1000u << u->steals_now);
                if (!u->t_retry) u->t_retry = 1;
            }
            return;
        }
    }
    uint32_t usb = rd8(INTRUSB);
    if (usb & INTRUSB_RESET) {
        u->resets++;
        if (u->resets <= 8u) wos_dbg_printf_raw(d, now, "usb: bus reset, %s speed", (rd8(POWER) & POWER_HSMODE) ? "high" : "full");
        u->hs = (rd8(POWER) & POWER_HSMODE) ? 1u : 0u;
        u->maxp = u->hs ? 512u : 64u;
        u->rx_n = 0;
        u->tx_n = u->tx_pos = u->tx_zlp = 0;
        set_state(u, WOS_USB_ATTACHED, now);
    }
    if (!u->maxp) {
        u->hs = (rd8(POWER) & POWER_HSMODE) ? 1u : 0u;
        u->maxp = u->hs ? 512u : 64u;
    }
    ep0_poll(d, now);
    if (u->state >= WOS_USB_READY) {
        bulk_tx(d, now);
        bulk_rx(d, now);
        bulk_tx(d, now);
    }
}

char *wos_usb_stats(WosDbg *d, char *o, const char *end) {
    WosUsb *u = &d->usb;
    o = wos_dbg_put(o, end, "usb.state", u->state);
    o = wos_dbg_put(o, end, "usb.gave_up", u->gave_up);
    o = wos_dbg_put(o, end, "usb.steals_now", u->steals_now);
    o = wos_dbg_puthex(o, end, "usb.last_reason", u->last_reason);
    o = wos_dbg_puthex(o, end, "usb.devctl", u->devctl);
    o = wos_dbg_puthex(o, end, "usb.found_devctl", u->devctl0);
    o = wos_dbg_put(o, end, "usb.hs", u->hs);
    o = wos_dbg_put(o, end, "usb.takes", u->takes);
    o = wos_dbg_put(o, end, "usb.steals", u->steals);
    o = wos_dbg_put(o, end, "usb.resets", u->resets);
    o = wos_dbg_put(o, end, "usb.setups", u->setups);
    o = wos_dbg_put(o, end, "usb.stalls", u->stalls);
    o = wos_dbg_put(o, end, "usb.reqs", u->reqs);
    o = wos_dbg_put(o, end, "usb.bad_reqs", u->bad_reqs);
    o = wos_dbg_put(o, end, "usb.rx_pkts", u->rx_pkts);
    o = wos_dbg_put(o, end, "usb.tx_pkts", u->tx_pkts);
    o = wos_dbg_put(o, end, "usb.ep0_timeouts", u->ep0_timeouts);
    o = wos_dbg_put(o, end, "usb.tx_timeouts", u->tx_timeouts);
    o = wos_dbg_put(o, end, "usb.polls", u->polls);
    o = wos_dbg_puthex(o, end, "usb.found_power", u->power0);
    o = wos_dbg_puthex(o, end, "usb.found_faddr", u->faddr0);
    o = wos_dbg_puthex(o, end, "usb.found_intrusbe", u->intrusbe0);
    o = wos_dbg_puthex(o, end, "usb.found_intrtxe", u->intrtxe0);
    o = wos_dbg_puthex(o, end, "usb.found_intrrxe", u->intrrxe0);
    return o;
}
