/* USB debug link in the WeaverOS-only build (os/usbdbg, docs/boot-flash-recovery.md).
 *
 * The stock kernel is gone, so nothing else owns the USB controller: the
 * main loop polls it (wos_dbg_service) on every spin. Only in STANDALONE
 * builds: in RAM mode the USB port is the libc_server link. */
#if STANDALONE
#include <stdint.h>
#include <stddef.h>
#include "../usbdbg/usbdbg_proto.c"
#include "../usbdbg/usbdbg_musb.c"
#include "syscode.h"

void wos_key(uint32_t code, uint32_t now);
void wos_key_up(uint32_t code);
int wos_charger_present(void);
extern uint32_t diag_frames;

static WosDbg dbg;
static const uint16_t *dbg_fb;
static uint32_t vbus, vbus_t;

void wos_dbg_start(const uint16_t *fb) {
	wos_dbg_init(&dbg);
	dbg_fb = fb;
}

void wos_dbg_log(const char *p, unsigned n) {
	wos_dbg_write(&dbg, sys_timer_ms(), p, n);
}

/* Main loop: cable check (ADI, at most every 250 ms), the USB link, and keys
 * the PC sent. */
void wos_dbg_service(void) {
	uint32_t now = sys_timer_ms(), code;
	int down;
	if (!vbus_t || now - vbus_t >= 250) {
		vbus_t = now ? now : 1;
		vbus = wos_charger_present() ? 1 : WOS_USB_VBUS_AUTO;
	}
	wos_usb_poll(&dbg, now, (int)vbus);
	while (wos_dbg_key_take(&dbg, &code, &down)) {
		if (down) wos_key(code, now);
		else wos_key_up(code);
	}
}

/* Panic / CPU exception: interrupts are off and the shell is dead; only the
 * link keeps running so the PC can read the log and memory. */
void wos_dbg_halt(void) {
	for (;;) {
		uint32_t now = sys_timer_ms();
		if (!vbus_t || now - vbus_t >= 250) {
			vbus_t = now ? now : 1;
			vbus = wos_charger_present() ? 1 : WOS_USB_VBUS_AUTO;
		}
		wos_usb_poll(&dbg, now, (int)vbus);
	}
}

uint32_t wos_dbg_usb_state(void) { return dbg.usb.state; }

size_t wos_dbg_port_stats(WosDbg *d, char *buf, size_t cap) {
	char *o = buf, *end = buf + cap - 1;
	(void)d;
	o = wos_dbg_put(o, end, "frames", diag_frames);
	o = wos_dbg_put(o, end, "vbus", vbus);
	*o = 0;
	return (size_t)(o - buf);
}
size_t wos_dbg_port_census(WosDbg *d, char *buf, size_t cap) { (void)d; (void)buf; (void)cap; return 0; }
const uint16_t *wos_dbg_port_screen(WosDbg *d, uint32_t *w, uint32_t *h) {
	(void)d; *w = 240; *h = 320; return dbg_fb;
}
int wos_dbg_port_addr_ok(WosDbg *d, uint32_t a, uint32_t n, int write) {
	uint32_t e = a + n;
	(void)d; (void)write;
	if (e < a) return 0;
	if (a >= 0x80000000u && e <= 0x84000000u) return 1;
	if (a >= 0x20000000u && e <= 0x21000000u) return 1;
	if (a >= 0x40000000u && e <= 0x41000000u) return 1;
	if (a >= 0x70000000u && e <= 0x71000000u) return 1;
	return 0;
}
const char *wos_dbg_port_build(WosDbg *d) { (void)d; return "weaveros-only"; }
uint32_t wos_dbg_port_now(WosDbg *d) { (void)d; return sys_timer_ms(); }
#endif
