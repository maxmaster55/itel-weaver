// SPDX-License-Identifier: GPL-2.0-only
/* fb: wtui's character grid drawn on the framebuffer (see fb.h). */
#include "fb.h"
#include "font.h"
#include <fcntl.h>
#include <linux/fb.h>
#include <linux/kd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>

static uint8_t *mem;		/* 16 bpp pixels */
static size_t memlen;
static int fbw, fbh, stride, tty_fd = -1, file_mode;
static char file_path[256];

int fb_open(const char *dev, const char *tty)
{
	struct fb_var_screeninfo v;
	struct fb_fix_screeninfo f;
	int fd = open(dev, O_RDWR);

	if (fd < 0)
		return -1;
	if (ioctl(fd, FBIOGET_VSCREENINFO, &v) || ioctl(fd, FBIOGET_FSCREENINFO, &f) || v.bits_per_pixel != 16) {
		close(fd);
		return -1;
	}
	fbw = (int)v.xres; fbh = (int)v.yres; stride = (int)f.line_length;
	memlen = (size_t)stride * (size_t)fbh;
	mem = mmap(NULL, memlen, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	close(fd);
	if (mem == MAP_FAILED) { mem = NULL; return -1; }
	/* graphics mode: fbcon stops drawing text and the cursor on this VT */
	if (tty) {
		tty_fd = open(tty, O_RDWR | O_NOCTTY);
		if (tty_fd >= 0) ioctl(tty_fd, KDSETMODE, KD_GRAPHICS);
	}
	memset(mem, 0, memlen);
	return 0;
}

int fb_open_file(const char *path, int w, int h)
{
	fbw = w; fbh = h; stride = w * 2;
	memlen = (size_t)stride * (size_t)h;
	mem = calloc(1, memlen);
	file_mode = 1;
	snprintf(file_path, sizeof file_path, "%s", path);
	return mem ? 0 : -1;
}

void fb_close(void)
{
	if (tty_fd >= 0) { ioctl(tty_fd, KDSETMODE, KD_TEXT); close(tty_fd); tty_fd = -1; }
	if (mem && !file_mode) { munmap(mem, memlen); mem = NULL; }
}

void fb_retake(void)
{
	if (tty_fd >= 0) ioctl(tty_fd, KDSETMODE, KD_GRAPHICS);
}

int fb_cols(void) { return fbw / FB_CW; }
int fb_rows(void) { return fbh / FB_CH; }

void fb_sync(void)
{
	if (!file_mode) return;
	char tmp[300];
	snprintf(tmp, sizeof tmp, "%s.tmp", file_path);
	FILE *o = fopen(tmp, "wb");
	if (!o) return;
	fwrite(mem, 1, memlen, o);
	fclose(o);
	rename(tmp, file_path);
}

static uint16_t c565(uint32_t c) { return (uint16_t)(((c >> 8) & 0xf800) | ((c >> 5) & 0x07e0) | ((c >> 3) & 0x1f)); }

/* our own glyphs, drawn into rows[10] (bit 0x80 = leftmost of 6). Lines sit
 * where CP437's do: vertical in column 3, horizontal in row 4. */
static void custom(uint8_t ch, uint8_t r[FB_CH])
{
	static const uint8_t tl[10] = { 0, 0, 0, 0, 0x0c, 0x10, 0x10, 0x10, 0x10, 0x10 };
	static const uint8_t bolt[10] = { 0x08, 0x10, 0x20, 0x78, 0x10, 0x20, 0x40, 0, 0, 0 };
	static const uint8_t dot[10] = { 0, 0, 0x30, 0x78, 0x78, 0x78, 0x30, 0, 0, 0 };
	memset(r, 0, FB_CH);
	switch (ch) {
	case 1: memcpy(r, tl, 10); r[4] = 0x0c; break;		/* ╭: ...##. then │ */
	case 2: memcpy(r, tl, 10); r[4] = 0xe0; break;		/* ╮ */
	case 3: for (int i = 0; i < 4; i++) r[i] = 0x10; r[4] = 0x0c; break;	/* ╰ */
	case 4: for (int i = 0; i < 4; i++) r[i] = 0x10; r[4] = 0xe0; break;	/* ╯ */
	case 5: for (int i = 0; i < 10; i++) { int w = i < 5 ? i + 1 : 10 - i; r[i] = (uint8_t)(0xfc << (6 - (w > 6 ? 6 : w)) & 0xfc); } break;
	case 6: for (int i = 0; i < 10; i++) { int w = i < 5 ? i + 1 : 10 - i; r[i] = (uint8_t)((0xfc >> (6 - (w > 6 ? 6 : w))) & 0xfc); } break;
	case 7: memcpy(r, dot, 10); break;
	case 15: memcpy(r, bolt, 10); break;
	default:
		if (ch >= G_E1 && ch <= G_E1 + 6) {	/* lower k/8 blocks */
			int k = ch - G_E1 + 1, h = (k * FB_CH + 4) / 8;
			for (int i = FB_CH - h; i < FB_CH; i++) r[i] = 0xfc;
		}
	}
}
/* ╭ and ╮: the arc needs the corner pixel moved; fix rows 4..5 */
static void fix_round(uint8_t ch, uint8_t r[FB_CH])
{
	if (ch == 1) { r[4] = 0x0c; r[5] = 0x10; }		/* ...##. / ...#.. */
	else if (ch == 2) { r[4] = 0xe0; r[5] = 0x10; }	/* ###... / ...#.. */
	else if (ch == 3) { r[3] = 0x10; r[4] = 0x0c; }
	else if (ch == 4) { r[3] = 0x10; r[4] = 0xe0; }
}

void fb_cell(int cx, int cy, uint8_t ch, uint32_t fg, uint32_t bg)
{
	if (!mem || cx < 0 || cy < 0 || (cx + 1) * FB_CW > fbw || (cy + 1) * FB_CH > fbh) return;
	uint8_t rows[FB_CH];
	if (ch && ch < 16) { custom(ch, rows); fix_round(ch, rows); }
	else memcpy(rows, font6x10 + (size_t)ch * FB_CH, FB_CH);
	uint16_t f = c565(fg), b = c565(bg);
	for (int y = 0; y < FB_CH; y++) {
		uint16_t *p = (uint16_t *)(mem + (size_t)(cy * FB_CH + y) * (size_t)stride) + cx * FB_CW;
		for (int x = 0; x < FB_CW; x++) p[x] = rows[y] & (0x80 >> x) ? f : b;
	}
}

const char *cp437_utf8(uint8_t c)
{
	static char one[2];
	switch (c) {
	case 1: return "╭"; case 2: return "╮"; case 3: return "╰"; case 4: return "╯";
	case 5: return "\xee\x82\xb0"; case 6: return "\xee\x82\xb2"; case 7: return "●";
	case 8: return "▁"; case 9: return "▂"; case 10: return "▃"; case 11: return "▄";
	case 12: return "▅"; case 13: return "▆"; case 14: return "▇"; case 15: return "ϟ";
	case 0x10: return "►"; case 0x11: return "◄"; case 0x1e: return "▲"; case 0x1f: return "▼";
	case 0xb0: return "░"; case 0xb1: return "▒"; case 0xb2: return "▓"; case 0xb3: return "│";
	case 0xb4: return "┤"; case 0xc3: return "├"; case 0xc4: return "─"; case 0xda: return "┌";
	case 0xbf: return "┐"; case 0xc0: return "└"; case 0xd9: return "┘"; case 0xdb: return "█";
	case 0xdc: return "▄"; case 0xdf: return "▀"; case 0xfa: return "·"; case 0xfe: return "■";
	}
	one[0] = (char)(c >= 32 && c < 127 ? c : '?');
	return one;
}
