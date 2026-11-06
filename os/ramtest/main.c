/* Living Pixels RAM test for the itel IT9220 (UMS9117).
 *
 * Runs from RAM in place of FDL2 (nothing is written to flash), on top of
 * fpdoom's UMS9117 system layer (LCD, keypad, timer).  A 40x53 grid of
 * 5 px cells on a 6 px pitch, as in os/living: embers rise from the strata
 * and leave cooling trails, "LIVING" breathes in the WIRE material, and any
 * key releases a burst of violet motes (the agent's colour).
 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include "syscode.h"

#define CS 6
#define CPX 5
#define COLS 40
#define ROWS 53

/* ---- display plumbing (fpdoom calls this before main) ---- */
void lcd_appinit(void) {
	struct sys_display *disp = &sys_data.display;
	disp->w2 = disp->w1;
	disp->h2 = disp->h1;
}

/* fpdoom asks the app how to translate keys; pass raw key codes through
 * (bit 15 = power key held), as fptest does. */
void keytrn_init(void) {
	uint8_t keymap[64];
	int i, j;
	sys_getkeymap(keymap);
	for (j = 0; j < 2; j++)
		for (i = 0; i < 64; i++)
			sys_data.keytrn[j][i] = keymap[i] | j << 15;
}

static uint16_t *fb;
static unsigned W, H, OX, OY;

#define RGB(r, g, b) (uint16_t)(((r) >> 3) << 11 | ((g) >> 2) << 5 | ((b) >> 3))

static uint32_t seed = 0x2545F491;
static unsigned rnd(void) {
	seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
	return seed;
}

/* ---- cells: an energy (0..255) and a material ---- */
enum { M_NONE, M_EMBER, M_MOTE, M_VIOLET, M_WIRE, M_STRATA };
static uint8_t energy[ROWS][COLS], mat[ROWS][COLS];

typedef struct { uint8_t r, g, b; } rgb;
static const rgb C_DORMANT = {20, 26, 36};
static const rgb C_EMBER = {181, 104, 58}, C_AMBER = {255, 176, 80};
static const rgb C_MOTE = {76, 126, 148}, C_COLD = {95, 211, 232};
static const rgb C_VIOLET = {169, 155, 255}, C_VCORE = {232, 224, 255};
static const rgb C_ST[3] = {{44, 54, 70}, {30, 37, 49}, {20, 25, 34}};

static rgb mix(rgb a, rgb b, unsigned t /* 0..256 */) {
	rgb c;
	c.r = a.r + (((int)b.r - a.r) * (int)t >> 8);
	c.g = a.g + (((int)b.g - a.g) * (int)t >> 8);
	c.b = a.b + (((int)b.b - a.b) * (int)t >> 8);
	return c;
}

/* WIRE material: dim at rest, glowing towards white (os/living palette::wire) */
static rgb wire(unsigned e /* 0..255 */) {
	rgb c; unsigned v;
	v = 46 + e * 109 / 255; c.r = v > 255 ? 255 : v;
	v = 127 + e * 144 / 255; c.g = v > 255 ? 255 : v;
	v = 143 + e * 169 / 255; c.b = v > 255 ? 255 : v;
	return c;
}

static rgb cell_color(unsigned y, unsigned x) {
	unsigned e = energy[y][x];
	switch (mat[y][x]) {
	case M_EMBER:
		if (e > 170) return mix(C_EMBER, C_AMBER, (e - 170) * 3);
		return mix(C_DORMANT, C_EMBER, e * 256 / 170);
	case M_MOTE:
		if (e > 170) return mix(C_MOTE, C_COLD, (e - 170) * 3);
		return mix(C_DORMANT, C_MOTE, e * 256 / 170);
	case M_VIOLET:
		if (e > 170) return mix(C_VIOLET, C_VCORE, (e - 170) * 3);
		return mix(C_DORMANT, C_VIOLET, e * 256 / 170);
	case M_WIRE: return wire(e);
	case M_STRATA: return C_ST[e];
	}
	return C_DORMANT;
}

static void draw_cell(unsigned y, unsigned x, uint16_t c) {
	uint16_t *p = fb + (OY + y * CS) * W + OX + x * CS;
	unsigned i, j;
	for (j = 0; j < CPX; j++, p += W)
		for (i = 0; i < CPX; i++) p[i] = c;
}

/* ---- 3x5 cell font, only the letters we need ---- */
/* bits: row-major, 15 bits, MSB = top-left */
static uint16_t enc(const char *s) {
	uint16_t v = 0; int i;
	for (i = 0; i < 15; i++) v = v << 1 | (s[i] == '#');
	return v;
}

static uint16_t word[6];
static uint8_t is_word[ROWS][COLS];
#define WORD_ROW 18

static void build_word(void) {
	/* hand-drawn so the shapes are obvious when reading the code */
	word[0] = enc("#..#..#..#..###"); /* L */
	word[1] = enc("###.#..#..#.###"); /* I */
	word[2] = enc("#.##.##.##.#.#."); /* V */
	word[3] = enc("###.#..#..#.###"); /* I */
	word[4] = enc("##.#.##.##.##.#"); /* N */
	word[5] = enc(".###..#.##.#.##"); /* G */
	{
		int k, i, x0 = (COLS - (6 * 4 - 1)) / 2;
		for (k = 0; k < 6; k++)
			for (i = 0; i < 15; i++)
				if (word[k] >> (14 - i) & 1)
					is_word[WORD_ROW + i / 3][x0 + k * 4 + i % 3] = 1;
	}
}

/* ---- particles ---- */
#define NP 30
static struct { int16_t x, y; int8_t dx, vy; uint8_t m, life; } P[NP];

static void spawn(int i, int x, int y, int m) {
	P[i].x = x << 4; P[i].y = y << 4;
	P[i].dx = (int)(rnd() % 7) - 3;
	P[i].vy = m == M_VIOLET ? -(int)(rnd() % 12) - 4 : -(int)(rnd() % 5) - 4;
	P[i].m = m; P[i].life = 70 + rnd() % 110;
}

static void burst(void) {
	int i, n = 0;
	for (i = 0; i < NP && n < 24; i++)
		if (P[i].m != M_VIOLET || P[i].life < 10) {
			spawn(i, COLS / 2 - 3 + rnd() % 7, WORD_ROW + 2, M_VIOLET);
			P[i].dx = (int)(rnd() % 17) - 8;
			P[i].vy = (int)(rnd() % 17) - 8;
			n++;
		}
}

#define STRATA_Y (ROWS - 6)

static void step(unsigned t) {
	unsigned x, y; int i;
	/* cool everything down */
	for (y = 0; y < STRATA_Y; y++)
		for (x = 0; x < COLS; x++) {
			unsigned e = energy[y][x];
			e = e > 6 ? e - 6 : 0;
			energy[y][x] = e;
			if (!e) mat[y][x] = M_NONE;
		}
	/* the word breathes: sine-ish via a triangle wave + ripple */
	{
		unsigned ph = t % 128, br = ph < 64 ? ph : 127 - ph; /* 0..63 */
		for (y = WORD_ROW; y < WORD_ROW + 5; y++)
			for (x = 0; x < COLS; x++)
				if (is_word[y][x]) {
					unsigned ripple = (x * 5 + t * 2) & 31;
					unsigned e = 60 + br * 2 + (ripple < 4 ? 70 : 0);
					if (energy[y][x] < e || mat[y][x] != M_VIOLET) {
						energy[y][x] = e > 255 ? 255 : e;
						mat[y][x] = M_WIRE;
					}
				}
	}
	/* particles */
	for (i = 0; i < NP; i++) {
		int cx, cy;
		if (!P[i].life) {
			spawn(i, rnd() % COLS, STRATA_Y, rnd() % 5 ? M_EMBER : M_MOTE);
			continue;
		}
		P[i].life--;
		if (!(rnd() & 7)) P[i].dx += (int)(rnd() % 3) - 1;
		P[i].x += P[i].dx; P[i].y += P[i].vy;
		cx = P[i].x >> 4; cy = P[i].y >> 4;
		if (cx < 0 || cx >= COLS || cy < 0 || cy >= STRATA_Y) { P[i].life = 0; continue; }
		if (is_word[cy][cx] && P[i].m != M_VIOLET) continue; /* pass behind the word */
		energy[cy][cx] = 255;
		mat[cy][cx] = P[i].m;
	}
}

static void render(void) {
	unsigned x, y;
	for (y = 0; y < ROWS; y++)
		for (x = 0; x < COLS; x++) {
			rgb c = cell_color(y, x);
			draw_cell(y, x, RGB(c.r, c.g, c.b));
		}
}

static void init_strata(void) {
	unsigned x, y;
	for (y = STRATA_Y; y < ROWS; y++)
		for (x = 0; x < COLS; x++) {
			/* stepped ground: a few uneven terraces */
			unsigned top = STRATA_Y + ((x / 7 + x / 3) % 3);
			if (y < top) continue;
			mat[y][x] = M_STRATA;
			energy[y][x] = y - top < 1 ? 0 : y - top < 3 ? 1 : 2;
		}
}

int main(int argc, char **argv) {
	struct sys_display *disp = &sys_data.display;
	void *mem; unsigned t = 0;
	(void)argc; (void)argv;

	W = disp->w2; H = disp->h2;
	printf("living pixels: display %ux%u\n", W, H);
	mem = malloc(W * H * 2 + 31);
	if (!mem) { printf("no memory\n"); return 1; }
	fb = (uint16_t*)(((intptr_t)mem + 31) & ~31);
	memset(fb, 0, W * H * 2);
	OX = W > COLS * CS ? (W - COLS * CS) / 2 + 1 : 0;
	OY = H > ROWS * CS ? (H - ROWS * CS) / 2 + 1 : 0;
	if (W < COLS * CS || H < ROWS * CS) printf("display smaller than the grid!\n");

	build_word();
	init_strata();
	sys_framebuffer(fb);
	sys_start();

	{
		/* Fixed 30 Hz simulation, render as fast as the LCD allows. */
		uint32_t next = sys_timer_ms(), stat0 = next;
		uint32_t frames = 0, t_render = 0, t_lcd = 0;
		for (;;) {
			uint32_t now, a, b, c;
			int type, key, n = 0;
			while ((type = sys_event(&key)) != EVENT_END) {
				if (type == EVENT_QUIT) goto out;
				if (type == EVENT_KEYDOWN) {
					printf("key 0x%02x\n", key & 0x7fff);
					burst();
				}
			}
			now = sys_timer_ms();
			while ((int32_t)(now - next) >= 0 && n < 4) {
				step(t++); next += 33; n++;
			}
			if ((int32_t)(now - next) >= 0) next = now; /* too far behind: drop steps */
			a = sys_timer_ms();
			render();
			b = sys_timer_ms();
			sys_start_refresh();
			sys_wait_refresh();
			c = sys_timer_ms();
			frames++; t_render += b - a; t_lcd += c - b;
			if (c - stat0 >= 2000) {
				printf("%u fps x10, render %u ms, lcd %u ms per frame\n",
					(unsigned)(frames * 10000 / (c - stat0)),
					(unsigned)(t_render / frames), (unsigned)(t_lcd / frames));
				stat0 = c; frames = t_render = t_lcd = 0;
			}
		}
	}
out:
	printf("bye\n");
	free(mem);
	return 0;
}
