/* fb: draws wtui's character grid on the LCD framebuffer itself, with the
 * kernel's 6x10 console font (CP437: box drawing and block glyphs) plus a few
 * glyphs of our own (rounded corners, powerline arrows, eighth blocks), in
 * 24-bit colour. The console is switched to graphics mode while wtui runs so
 * fbcon does not draw over it. */
#ifndef WTUI_FB_H
#define WTUI_FB_H
#include <stdint.h>

#define FB_CW 6		/* cell size */
#define FB_CH 10

/* our glyphs (codes 0x01..0x0F, which CP437 uses for smileys and such) */
#define G_TL "\x01"	/* rounded corners */
#define G_TR "\x02"
#define G_BL "\x03"
#define G_BR "\x04"
#define G_PR "\x05"	/* powerline: solid triangle pointing right */
#define G_PL "\x06"	/* pointing left */
#define G_DOT "\x07"	/* filled circle */
#define G_E1 8		/* 0x08..0x0E: lower 1/8 .. 7/8 blocks */
#define G_BOLT "\x0F"	/* lightning (charging) */
/* CP437 */
#define G_H "\xC4"
#define G_V "\xB3"
#define G_LT "\xC3"	/* ├ */
#define G_RT "\xB4"	/* ┤ */
#define G_FULL "\xDB"
#define G_LIGHT "\xB0"	/* ░ */
#define G_MED "\xB1"
#define G_RIGHT "\x10"	/* ► */
#define G_LEFT "\x11"
#define G_MID "\xFA"	/* · */

int fb_open(const char *dev, const char *tty);	/* 0 ok */
int fb_open_file(const char *path, int w, int h);	/* host test: raw RGB565 file */
void fb_close(void);
void fb_retake(void);	/* graphics mode again (after another program had the screen) */
int fb_cols(void);
int fb_rows(void);
void fb_cell(int cx, int cy, uint8_t ch, uint32_t fg, uint32_t bg);
void fb_sync(void);	/* file mode: write the file */
/* UTF-8 for a grid character (host terminal output) */
const char *cp437_utf8(uint8_t c);
#endif
