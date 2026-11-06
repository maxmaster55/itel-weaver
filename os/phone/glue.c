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

void wos_c_log(const char *p, unsigned n) {
	printf("%.*s\n", (int)n, p);
}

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
	weaver_torch_set(0);
	wos_storage_init();
	printf("WeaverOS: display %ux%u\n", disp->w2, disp->h2);
	if (disp->w2 != 240 || disp->h2 != 320) {
		printf("WeaverOS: expected a 240x320 panel\n");
		return 1;
	}
	fb = wos_init(sys_timer_ms());
	sys_framebuffer(fb);
	sys_start();

	next = stat0 = sys_timer_ms();
	for (;;) {
		int type, key, pb;
		static int pb_last, held;
		uint32_t now, flags, a, step;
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
		pb = keypad_read_pb() & 1;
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
	return 0;
}
