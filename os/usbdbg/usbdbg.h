/* WeaverOS USB debug link (docs/boot-flash-recovery.md).
 *
 * The phone's own USB port, driven bare-metal and polled: no interrupts, no
 * DMA, so it can run under the stock kernel (hosted build) without handing
 * the stock ISR anything, and in the WeaverOS-only build where nothing else
 * owns the controller. The Linux host tool is src/dumper/itel_debug.py.
 *
 * Rules this code keeps for the hosted UserImg blob:
 *   - no .data/.bss: all state lives in a caller-owned WosDbg block;
 *   - strict alignment: byte copies or aligned word accesses only;
 *   - every wait is bounded;
 *   - nothing here allocates, sleeps or calls the stock kernel.
 *
 * Two layers:
 *   usbdbg_proto.c  log ring, request decoding, answers (no hardware);
 *   usbdbg_musb.c   the UMS9117 USB controller (Mentor MUSB core, the same
 *                   registers fpdoom's ums9117/usbio.c uses), PIO only.
 *
 * Each build supplies the wos_dbg_port_* functions (see the bottom). */
#ifndef WOS_USBDBG_H
#define WOS_USBDBG_H
#include <stdint.h>
#include <stddef.h>
#include <stdarg.h>

#define WOS_DBG_PROTO      1u
#define WOS_DBG_RING       16384u          /* log ring, power of two */
#define WOS_DBG_REQ_MAX    1024u           /* request payload */
#define WOS_DBG_RESP_MAX   4096u           /* answer payload */
#define WOS_DBG_HDR        8u
#define WOS_DBG_KEYQ       8u              /* injected keys waiting for the UI task */

/* Request:  'W' 'D' cmd seq len16 0 0  payload[len]
 * Answer:   'w' 'd' cmd seq len16 status flags  payload[len]
 * All numbers little endian. One request at a time; the phone NAKs the next
 * request until the answer has gone out. */
enum {
    WOS_DBG_HELLO  = 0x01, /* -> text: protocol, build, screen size, uptime */
    WOS_DBG_STATS  = 0x02, /* -> text: "name value" lines (counters) */
    WOS_DBG_LOG    = 0x03, /* u32 cursor -> u32 from, u32 next, bytes */
    WOS_DBG_PEEK   = 0x04, /* u32 addr, u16 len, u8 width -> bytes */
    WOS_DBG_POKE   = 0x05, /* u32 addr, u8 width, u8 0, bytes -> nothing */
    WOS_DBG_SCREEN = 0x06, /* u32 offset, u16 len -> RGB565 bytes */
    WOS_DBG_KEY    = 0x07, /* u32 stock key code, u8 0 up / 1 down / 2 press */
    WOS_DBG_CENSUS = 0x08, /* -> text: stock signal census (hosted) */
};
enum {
    WOS_DBG_OK = 0, WOS_DBG_EBADCMD = 1, WOS_DBG_EARGS = 2, WOS_DBG_EDENIED = 3,
    WOS_DBG_ENONE = 4, WOS_DBG_EFULL = 5,
};

/* USB link states (shown on the phone as U<n>). */
enum {
    WOS_USB_OFF = 0,        /* not started / no cable */
    WOS_USB_DISCONNECT = 1, /* took the controller, held off the bus */
    WOS_USB_ATTACHED = 2,   /* on the bus, waiting for the PC */
    WOS_USB_READY = 3,      /* PC configured us */
    WOS_USB_TALKING = 4,    /* at least one request answered */
};

typedef struct {
    /* link */
    uint32_t state;
    uint32_t t_state;        /* tick the state started */
    uint32_t t_check;        /* last ownership check */
    uint32_t t_tx;           /* last progress of the answer being sent */
    uint32_t hs;             /* 1 = high speed (512-byte packets) */
    uint32_t maxp;
    uint32_t addr_pending;
    /* counters (STATS "usb.*") */
    uint32_t takes, steals, resets, setups, stalls, rx_pkts, tx_pkts, reqs, bad_reqs,
             ep0_timeouts, tx_timeouts, polls;
    uint8_t power0, intrusbe0, faddr0, devctl0; /* controller state found at the first take */
    /* cable and backing off (device result 2026-11-10: plugging the cable
     * in disconnected the phone over and over) */
    uint32_t t_cable;        /* cable seen continuously since; 0 = not seen */
    uint32_t t_retry;        /* after a steal: hands off until this tick */
    uint32_t steals_now;     /* steals since this cable went in */
    uint32_t gave_up;        /* 1 = left the port to stock until the cable is re-plugged */
    uint32_t last_reason;    /* why the last steal: 1 irq enables, 2 off the bus, 4 endpoint, 8 DMA */
    uint32_t devctl;         /* DEVCTL, read every poll (bits 4:3 = VBUS level) */
    uint32_t vbus_seen;      /* DEVCTL has shown VBUS valid: it can be trusted for cable-out */
    uint32_t t_nocable;      /* no cable seen since (debounce, 1 s) */
    uint8_t save_power, save_usbe; uint16_t save_txe, save_rxe; /* stock's, at the last take */
    uint16_t intrtxe0, intrrxe0;
    /* request being received */
    uint32_t rx_n;
    uint8_t rx[WOS_DBG_HDR + WOS_DBG_REQ_MAX];
    /* answer being sent */
    uint32_t tx_n, tx_pos, tx_zlp;
    uint8_t tx[WOS_DBG_HDR + WOS_DBG_RESP_MAX];
} WosUsb;

typedef struct {
    uint32_t magic;
    uint32_t enabled;
    /* log ring: head counts every byte ever written; the ring keeps the last
     * WOS_DBG_RING of them. */
    volatile uint32_t head;  /* reserved with IRQs masked (ring_reserve) */
    uint32_t dropped;
    char ring[WOS_DBG_RING];
    /* keys from the PC for the UI task (wos_dbg_key_take) */
    volatile uint32_t kq_w, kq_r;
    uint32_t kq[WOS_DBG_KEYQ];
    WosUsb usb;
} WosDbg;

#define WOS_DBG_MAGIC 0x57444247u /* 'WDBG' */

/* ---- protocol layer (usbdbg_proto.c) ---- */
void wos_dbg_init(WosDbg *d);
/* Append one line (a newline is added) stamped with the tick. Safe from any
 * context; a NULL d does nothing. */
void wos_dbg_write(WosDbg *d, uint32_t now, const char *s, size_t n);
/* printf subset: %d %u %x %X %p %s %c %%, with width and 0 flag (%08x). */
void wos_dbg_vprintf(WosDbg *d, uint32_t now, const char *fmt, va_list ap);
void wos_dbg_printf_raw(WosDbg *d, uint32_t now, const char *fmt, ...);
size_t wos_dbg_vformat(char *buf, size_t cap, const char *fmt, va_list ap);
size_t wos_dbg_format(char *buf, size_t cap, const char *fmt, ...);
/* Decode one complete request (header + payload) and build the answer into
 * out (header + payload). Returns the answer length. */
size_t wos_dbg_handle(WosDbg *d, const uint8_t *req, size_t n, uint8_t *out, size_t cap);
/* UI task: next injected key. Returns 1 and fills code/down, or 0. */
int wos_dbg_key_take(WosDbg *d, uint32_t *code, int *down);
/* Text helpers for STATS builders. */
char *wos_dbg_put(char *o, const char *end, const char *name, uint32_t v);
char *wos_dbg_puthex(char *o, const char *end, const char *name, uint32_t v);

/* ---- USB layer (usbdbg_musb.c) ---- */
/* Call every few ms (hosted: a 10 ms stock timer; WeaverOS-only: every pass
 * of the main loop). vbus: 0 no cable, 1 cable, WOS_USB_VBUS_AUTO = decide
 * from the controller (DEVCTL VBUS level, or stock already enumerated).
 * Never blocks for more than ~2 ms. */
#define WOS_USB_VBUS_AUTO 2
void wos_usb_poll(WosDbg *d, uint32_t now, int vbus);
/* Drop off the bus (hand-back, shutdown). */
void wos_usb_stop(WosDbg *d);
char *wos_usb_stats(WosDbg *d, char *o, const char *end);

/* ---- supplied by each build (d is the build's own block, so these work
 * from timer context too) ---- */
/* Counters for STATS, as "name value\n" lines. */
size_t wos_dbg_port_stats(WosDbg *d, char *buf, size_t cap);
/* Signal census text (hosted), or 0. */
size_t wos_dbg_port_census(WosDbg *d, char *buf, size_t cap);
/* What is on the panel now: RGB565, width and height, or NULL. */
const uint16_t *wos_dbg_port_screen(WosDbg *d, uint32_t *w, uint32_t *h);
/* May the PC read (write = 0) or write (write = 1) [addr, addr + len)? */
int wos_dbg_port_addr_ok(WosDbg *d, uint32_t addr, uint32_t len, int write);
/* Build name for HELLO ("hosted", "weaveros-only"). */
const char *wos_dbg_port_build(WosDbg *d);
/* Milliseconds since boot. */
uint32_t wos_dbg_port_now(WosDbg *d);
#endif
