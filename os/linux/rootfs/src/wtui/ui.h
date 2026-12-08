/* ui.h: what the parts of wtui share (wtui.c: grid, widgets, phone screens;
 * apps.c: the other apps). */
#ifndef WTUI_UI_H
#define WTUI_UI_H
#include "modem.h"
#include <stdint.h>
#include <sys/types.h>

#define DATA_DIR "/sdcard/.weaveros"
#define TAP_MS 1000

enum { C_GROUND, C_DANGER, C_OK, C_ACCENT, C_LINE, C_FROST, C_INK, C_DIM,
       C_BAR, C_SEL, C_WARN, C_BLACK, C_FAINT, C_A0, C_A1, C_A2, C_COUNT };	/* <= 16 (4-bit attrs) */

extern int W, H, host_mode;
extern const char *data_dir;
extern struct mstatus ms;

/* grid and widgets (wtui.c) */
void put(int x, int y, uint8_t ch, int fg, int bg);
void txt(int x, int y, int fg, int bg, const char *fmt, ...) __attribute__((format(printf, 5, 6)));	/* bg < 0: keep */
void rtxt(int y, int fg, int bg, const char *fmt, ...) __attribute__((format(printf, 4, 5)));
void fill(int y, int ch, int fg, int bg);
void box(int x, int y, int w, int h, const char *ttl, int fg);
void divider(int x, int w, int y, const char *label, int fg);
void frame(const char *ttl);
void selbar(int y);
int keycap(int x, int y, const char *k, const char *label, int fg);
void item(int x, int y, int w, const char *label, int on, int fg);
void gauge(int x, int y, int w, int pct, int fg);
void sigbars(int x, int y, int n, int fg, int bg);
void footer(const char *l, const char *m, const char *r);
void status_title(const char *l);
void notice(void);
void kv(int y, const char *k, int vc, const char *fmt, ...) __attribute__((format(printf, 4, 5)));
void dotstate(int x, int y, int ok, const char *s);
void inputline(int y, const char *s, int max);
void bigtext(int y, int fg, const char *s);
void clock_str(char *tm, size_t n, const char *f);
void say(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
long now_ms(void);
int digit_of(int code);
char *path(const char *f);
void digits_only(const char *s, char *d, size_t n);
const char *name_of(const char *num);
/* run a full-screen program (keypad and screen handed over), back after it */
int run_external(char *const argv[]);
void go_home(void);

/* T9 typing */
enum { M_LOWER, M_UPPER, M_DIGIT, M_COUNT };
struct t9 {
	int mode, last, idx, held, shell;
	long ms;
	void (*put)(void *, char);
	void (*erase)(void *);
	void *ctx;
};
int t9_key(struct t9 *t, int code, int val);
const char *t9_label(const struct t9 *t);

/* apps.c */
void apps_draw(int app);
void apps_key(int app, int code, int val);	/* val: 1 down, 2 repeat */
void apps_enter(int app);
int apps_tick(void);	/* 1 s: an app that must show now (alarm, timer), or -1 */
int apps_ringing(void);
void dial_number(const char *num);
enum { A_APPS, A_FILES, A_TORCH, A_CLOCK, A_LOG, A_COUNT };
#endif
