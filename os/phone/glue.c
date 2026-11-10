/* WeaverOS RAM mode: the hardware side.
 *
 * fpdoom's UMS9117 system layer gives us the LCD, keypad and timer; the
 * shell itself is Rust (libwos_phone.a, see src/lib.rs). This file turns
 * on the FPU, hands the shell's framebuffer to the LCD driver and runs the
 * loop: keys in, frames out, LCD refreshed only when something changed.
 */
#include <stdint.h>
#include <stdio.h>
#include "syscode.h"
#include "torch.h"
#include "haptics.h"

uint16_t *wos_init(uint32_t now);
void wos_key(uint32_t code, uint32_t now);
void wos_key_up(uint32_t code);
uint32_t wos_frame(uint32_t now);
uint32_t wos_fps(void);
int wos_storage_init(void);

void lcd_appinit(void) {
	struct sys_display *disp = &sys_data.display;
	disp->w2 = disp->w1;
	disp->h2 = disp->h1;
}

/* Raw keymap passthrough (bit 15 = power key held). */
void keytrn_init(void) {
	uint8_t keymap[64];
	int i, j;
	sys_getkeymap(keymap);
	for (j = 0; j < 2; j++)
		for (i = 0; i < 64; i++)
			sys_data.keytrn[j][i] = keymap[i] | j << 15;
}

int keypad_read_pb(void);

#if STANDALONE
void wos_dbg_start(const uint16_t *fb);
void wos_dbg_service(void);
void wos_dbg_log(const char *p, unsigned n);
uint32_t wos_dbg_usb_state(void);
void wos_dbg_halt(void) __attribute__((noreturn));
#endif

/* After a panic or CPU exception: stop, but keep answering the PC so
 * `itel-debug log` / `peek` still work (WeaverOS-only build). */
void wos_c_halt(void) __attribute__((noreturn));
void wos_c_halt(void) {
#if STANDALONE
	wos_dbg_halt();
#else
	for (;;) {}
#endif
}

void wos_c_log(const char *p, unsigned n) {
#if STANDALONE
	wos_dbg_log(p, n); /* the USB debug ring (usbdbg_link.c): stdio is a sink here */
#endif
	printf("%.*s\n", (int)n, p);
}

/* ---------------------------------------------------------------- fatal
 * Panics (src/lib.rs) and CPU exceptions paint a red screen with the
 * reason, so a phone with no USB log still says why it stopped. */
void wos_fatal_text(const char *p, unsigned n);

void wos_c_fatal_show(void) {
	sys_start_refresh();
	sys_wait_refresh();
}

#if STANDALONE
static const uint16_t hexfont[16] = { /* 3x5, bit 14 = top left */
	0x7b6f, 0x2c97, 0x73e7, 0x73cf, 0x5bc9, 0x79cf, 0x79ef, 0x7249,
	0x7bef, 0x7bcf, 0x7bed, 0x6bae, 0x7927, 0x6b6e, 0x79e7, 0x79e4 };

/* `n` hex digits of v at (x, y), 2x scale, on a black box. */
static void draw_hex(uint16_t *fb, int x, int y, uint32_t v, int n, uint16_t c) {
	int d, r, k;
	for (r = -1; r < 11; r++)
		for (k = -1; k < n * 8; k++)
			if (x + k >= 0 && x + k < 240 && y + r >= 0 && y + r < 320)
				fb[(y + r) * 240 + x + k] = 0;
	for (d = 0; d < n; d++) {
		uint16_t g = hexfont[(v >> (4 * (n - 1 - d))) & 15];
		for (r = 0; r < 5; r++)
			for (k = 0; k < 3; k++)
				if (g & 1 << (14 - r * 3 - k)) {
					int px = x + d * 8 + k * 2, py = y + r * 2;
					fb[py * 240 + px] = c; fb[py * 240 + px + 1] = c;
					fb[(py + 1) * 240 + px] = c; fb[(py + 1) * 240 + px + 1] = c;
				}
	}
}

static void put_hex(char *b, unsigned *n, uint32_t v) {
	int i;
	for (i = 7; i >= 0; i--) b[(*n)++] = "0123456789ABCDEF"[(v >> (4 * i)) & 15];
}

static void put_str(char *b, unsigned *n, const char *s) {
	while (*s) b[(*n)++] = *s++;
}

uint32_t diag_frames; /* also read by usbdbg_link.c */
static uint32_t diag_start_ms;
extern unsigned sys_lcd_timeouts, sys_adi_timeouts;

/* Called from the vectors below in abort/undefined mode. */
__attribute__((used, noinline, externally_visible))
void wos_exception(uint32_t type, uint32_t lr, uint32_t spsr) {
	static const char *const names[] = { "RESET", "UNDEF", "SVC", "PREFETCH ABORT",
		"DATA ABORT", "?", "IRQ", "FIQ" };
	uint32_t dfsr, dfar, ifsr, ifar;
	char b[200]; unsigned n = 0;
	__asm__ volatile("mrc p15, 0, %0, c5, c0, 0" : "=r"(dfsr));
	__asm__ volatile("mrc p15, 0, %0, c6, c0, 0" : "=r"(dfar));
	__asm__ volatile("mrc p15, 0, %0, c5, c0, 1" : "=r"(ifsr));
	__asm__ volatile("mrc p15, 0, %0, c6, c0, 2" : "=r"(ifar));
	put_str(b, &n, "CPU "); put_str(b, &n, names[type & 7]);
	put_str(b, &n, "   LR "); put_hex(b, &n, lr);
	put_str(b, &n, "   SPSR "); put_hex(b, &n, spsr);
	put_str(b, &n, "   DFSR "); put_hex(b, &n, dfsr);
	put_str(b, &n, "   DFAR "); put_hex(b, &n, dfar);
	put_str(b, &n, "   IFSR "); put_hex(b, &n, ifsr);
	put_str(b, &n, "   IFAR "); put_hex(b, &n, ifar);
	put_str(b, &n, "   FRAMES "); put_hex(b, &n, diag_frames);
	put_str(b, &n, "   MS "); put_hex(b, &n, sys_timer_ms());
	wos_fatal_text(b, n);
	wos_c_log(b, n);
	wos_c_halt();
}

__asm__(
	".section .text.wos_vectors, \"ax\", %progbits\n"
	".balign 32\n"
	".arm\n"
	"wos_vectors:\n"
	"	b .\n"			/* reset */
	"	b 1f\n"		/* undefined */
	"	b .\n"			/* svc */
	"	b 3f\n"		/* prefetch abort */
	"	b 4f\n"		/* data abort */
	"	b .\n"
	"	b 6f\n"		/* irq: never enabled */
	"	b 7f\n"		/* fiq */
	"1:	mov r0, #1\n	b 9f\n"
	"3:	mov r0, #3\n	b 9f\n"
	"4:	mov r0, #4\n	b 9f\n"
	"6:	mov r0, #6\n	b 9f\n"
	"7:	mov r0, #7\n	b 9f\n"
	"9:	mov r1, lr\n	mrs r2, spsr\n"
	"	ldr r3, =wos_exception\n	blx r3\n	b .\n"
	".ltorg\n"
	".text\n");

static uint64_t exc_stack[2][1024];

/* Vectors at our own table (the stock ones are gone) and a stack for
 * each exception mode, so a fault shows a red screen instead of a hang. */
static void vectors_on(void) {
	extern char wos_vectors[];
	uint32_t sctlr;
	__asm__ volatile("mcr p15, 0, %0, c12, c0, 0\n\tisb" :: "r"(wos_vectors));
	/* ARM-state vectors, low vectors: clear TE (the Thumb stock kernel may
	 * have set it) and V */
	__asm__ volatile("mrc p15, 0, %0, c1, c0, 0" : "=r"(sctlr));
	sctlr &= ~(1u << 30 | 1u << 13);
	__asm__ volatile("mcr p15, 0, %0, c1, c0, 0\n\tisb" :: "r"(sctlr));
	register uint64_t *abt __asm__("r0") = &exc_stack[0][1024];
	register uint64_t *und __asm__("r1") = &exc_stack[1][1024];
	__asm__ volatile(
		"mrs r3, cpsr\n\t"
		"cps #0x17\n\t" "mov sp, %0\n\t"
		"cps #0x1b\n\t" "mov sp, %1\n\t"
		"msr cpsr_c, r3"
		:: "r"(abt), "r"(und) : "r3", "memory");
}

/* Bottom-left: frames drawn, ms timer, LCD waits that timed out, ADI
 * accesses that timed out. */
__attribute__((unused))
static void diag_overlay(uint16_t *fb, uint32_t now) {
	draw_hex(fb, 2, 306, diag_frames, 5, 0xffe0);
	draw_hex(fb, 46, 306, now, 8, 0x07ff);
	draw_hex(fb, 114, 306, sys_lcd_timeouts, 3, 0xf81f);
	draw_hex(fb, 146, 306, sys_adi_timeouts, 3, 0xffff);
	draw_hex(fb, 178, 306, diag_start_ms, 5, 0x07e0);	/* when WeaverOS started */
	draw_hex(fb, 226, 306, wos_dbg_usb_state(), 1, 0xfd20);	/* USB debug link state */
}
#endif

/* LLVM may emit bcmp for slice compares; fpdoom's libc has only memcmp. */
int memcmp(const void *a, const void *b, unsigned n);
int bcmp(const void *a, const void *b, unsigned n) { return memcmp(a, b, n); }

/* The shell is float-heavy (springs, easing): give it the VFP.
 * CPACR: full access to cp10/cp11, then FPEXC.EN. */
static void fpu_on(void) {
	uint32_t r;
	__asm__ volatile("mrc p15, 0, %0, c1, c0, 2" : "=r"(r));
	r |= 0xf << 20;
	__asm__ volatile("mcr p15, 0, %0, c1, c0, 2\n\tisb" :: "r"(r));
	__asm__ volatile(".fpu vfpv4\n\tvmsr fpexc, %0" :: "r"(1u << 30));
}

int main(int argc, char **argv) {
	struct sys_display *disp = &sys_data.display;
	uint16_t *fb;
	uint32_t next, stat0, frames = 0, refreshes = 0, t_draw = 0;
	(void)argc; (void)argv;

	fpu_on();
#if STANDALONE
	diag_start_ms = sys_timer_ms();
	vectors_on();
#endif
	weaver_torch_set(0);
	weaver_vibrate_set(0);
	weaver_keylight_set(8);
	wos_storage_init();
	printf("WeaverOS: display %ux%u\n", disp->w2, disp->h2);
	if (disp->w2 != 240 || disp->h2 != 320) {
		printf("WeaverOS: expected a 240x320 panel\n");
		return 1;
	}
	fb = wos_init(sys_timer_ms());
#if STANDALONE
	wos_dbg_start(fb);
#endif
	sys_framebuffer(fb);
	sys_start();

	next = stat0 = sys_timer_ms();
	for (;;) {
		int type, key, pb;
		static int pb_last, held;
		uint32_t now, flags, a, step;
#if STANDALONE
		wos_dbg_service();
#endif
		while ((type = sys_event(&key)) != EVENT_END) {
			if (type == EVENT_QUIT) goto out;
			if (type == EVENT_KEYDOWN) {
				printf("key 0x%04x\n", key);
				held++;
				wos_key((uint32_t)key, sys_timer_ms());
			} else if (type == EVENT_KEYUP) {
				wos_key_up((uint32_t)key);
				if (held) held--;
			}
			next = sys_timer_ms(); /* react to keys right away */
		}
		/* The red key is the power button: not in the keypad matrix, so
		 * fpdoom only uses it as a modifier. Poll it and send it alone as
		 * 0x8000 (End). */
#if STANDALONE
		{	/* the power key is read over the shared ADI bus: not every spin */
			static uint32_t pb_t;
			uint32_t t = sys_timer_ms();
			if (t - pb_t >= 20) { pb_t = t; pb = keypad_read_pb() & 1; }
			else pb = pb_last;
		}
#else
		pb = keypad_read_pb() & 1;
#endif
		if (pb && !pb_last) {
			printf("key 0x8000 (power)\n");
			wos_key(0x8000, sys_timer_ms());
			next = sys_timer_ms();
		} else if (!pb && pb_last) {
			wos_key_up(0x8000);
		}
		pb_last = pb;
		now = sys_timer_ms();
		if ((int32_t)(now - next) < 0) continue;

		a = sys_timer_ms();
		flags = wos_frame(now);
		t_draw += sys_timer_ms() - a;
		frames++;
#if STANDALONE
		diag_frames++;
#endif
#if STANDALONE && defined(WOS_DIAG)
		/* diag build (-DWOS_DIAG): show the counters, refresh every 250 ms.
		 * Off by default: the panel then only refreshes on changes. */
		diag_overlay(fb, now);
		flags |= 1;
#endif
		if (flags & 1) {
			sys_start_refresh();
			sys_wait_refresh();
			refreshes++;
		}
		/* Animating: the shell's frame rate. Still: once every 250 ms is
		 * enough for the clock. Asleep: only keys and alarms. */
		/* A held key needs ticks for repeat/long press, so stay at the
		 * frame rate while one is down. */
		step = flags & 2 || held ? 1000 / wos_fps() : 250;
		if (flags & 4) step = 500;
		next = now + step;

		if (now - stat0 >= 5000) {
			printf("frames %u, lcd %u, draw %u ms avg\n", (unsigned)frames,
				(unsigned)refreshes, (unsigned)(frames ? t_draw / frames : 0));
			stat0 = now; frames = refreshes = t_draw = 0;
		}
	}
out:
	weaver_torch_set(0);
	weaver_vibrate_set(0);
	weaver_keylight_set(0);
	return 0;
}
