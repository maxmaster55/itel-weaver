/* wtui: the WeaverOS terminal UI for the itel IT9220 (Linux console).
 *
 *   wtui [--host] [--fake] [--input DEV] [--tty DEV]
 *
 * Draws text on the fbcon console with ANSI escapes (16 colours, palette set
 * with ESC ] P), reads the keypad from /dev/input/event0 (grabbed), talks to
 * the modem in mocord (modem.c). --host reads keys from stdin instead (test
 * keys: 0-9 * # o=OK u d l r arrows [=left soft ]=right soft g=green e=red
 * E=hold red Z=hold 0 q=quit); --fake uses canned modem replies.
 * Replaces /bin/weaveros and t9keys.  Layout is ASCII only (the console font
 * has no box or block glyphs we can rely on).
 */
#define _GNU_SOURCE
#include "ui.h"
#include "fb.h"
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>


/* ---- colours ------------------------------------------------------------------
 * A terminal palette of 16 entries (24-bit). On the LCD wtui draws the cells
 * itself (fb.c); on a host terminal it writes truecolour ANSI. */
static const char *const accent_name[3] = { "Ember", "Amber", "Frost" };
static const uint32_t accent_rgb[3] = { 0xff8a3d, 0xffc857, 0x5ccfe6 };
static const uint32_t pal_rgb[C_COUNT] = {
	0x0e1014,	/* ground: terminal background */
	0xff6b6b,	/* danger */
	0x9fe07a,	/* ok */
	0,		/* accent: from the theme */
	0x3a3f4c,	/* line: box borders */
	0x5ccfe6,	/* frost */
	0xdde3ee,	/* ink */
	0x8a93a6,	/* dim */
	0x1b1f27,	/* bar: status and key bars */
	0x2a3140,	/* sel: selected row */
	0xf2cc60,	/* warn */
	0x0e1014,	/* black: text on the accent */
	0x262b35,	/* faint: empty gauge cells, shadows */
	0, 0, 0,	/* the three accents, for the settings swatches */
};
static int theme;
static uint32_t col(int i) { return i == C_ACCENT ? accent_rgb[theme] : i >= C_A0 ? accent_rgb[i - C_A0] : pal_rgb[i]; }
static void set_palette(int fd) { (void)fd; }

/* ---- screen grid ----------------------------------------------------------- */
int W = 40, H = 32;
static uint8_t *bc, *ba, *fc, *fa;	/* back/front chars, attrs */
static int out_fd = 1, use_fb, theme_drawn = -1;
#define ATTR(f, b) ((uint8_t)((f) | ((b) << 4)))
#define A_NORM ATTR(C_INK, C_GROUND)

static void grid_alloc(void)
{
	free(bc); free(ba); free(fc); free(fa);
	size_t n = (size_t)W * H;
	bc = malloc(n); ba = malloc(n); fc = malloc(n); fa = malloc(n);
	memset(bc, ' ', n); memset(ba, A_NORM, n);
	memset(fc, 0, n); memset(fa, 0, n);	/* differs: forces full redraw */
}
static void clear_grid(void) { memset(bc, ' ', (size_t)W * H); memset(ba, A_NORM, (size_t)W * H); }

void put(int x, int y, uint8_t ch, int fg, int bg)
{
	if (x >= 0 && x < W && y >= 0 && y < H) { bc[y * W + x] = ch; ba[y * W + x] = ATTR(fg, bg); }
}
static int bg_at(int x, int y) { return x >= 0 && x < W && y >= 0 && y < H ? ba[y * W + x] >> 4 : C_GROUND; }
/* text keeps the background already there (panels, selection bars) when bg < 0 */
void txt(int x, int y, int fg, int bg, const char *fmt, ...)
{
	char s[128];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s, sizeof s, fmt, ap);
	va_end(ap);
	if (y < 0 || y >= H) return;
	for (int i = 0; s[i] && x + i < W; i++)
		if (x + i >= 0) put(x + i, y, (uint8_t)s[i], fg, bg < 0 ? bg_at(x + i, y) : bg);
}
void rtxt(int y, int fg, int bg, const char *fmt, ...)	/* right aligned, 1 col margin */
{
	char s[128];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s, sizeof s, fmt, ap);
	va_end(ap);
	txt(W - 1 - (int)strlen(s), y, fg, bg, "%s", s);
}
void fill(int y, int ch, int fg, int bg)
{
	for (int x = 0; x < W; x++) put(x, y, (uint8_t)ch, fg, bg);
}
static void hline(int x0, int x1, int y, int fg)
{
	for (int x = x0; x <= x1; x++) put(x, y, 0xC4, fg, bg_at(x, y));
}

/* ---- widgets ------------------------------------------------------------------ */
/* rounded box with a title in the top border: ╭─ title ───╮ */
void box(int x, int y, int w, int h, const char *ttl, int fg)
{
	put(x, y, 1, fg, C_GROUND); put(x + w - 1, y, 2, fg, C_GROUND);
	put(x, y + h - 1, 3, fg, C_GROUND); put(x + w - 1, y + h - 1, 4, fg, C_GROUND);
	hline(x + 1, x + w - 2, y, fg); hline(x + 1, x + w - 2, y + h - 1, fg);
	for (int j = y + 1; j < y + h - 1; j++) { put(x, j, 0xB3, fg, C_GROUND); put(x + w - 1, j, 0xB3, fg, C_GROUND); }
	if (ttl && ttl[0]) txt(x + 2, y, C_ACCENT, C_GROUND, " %s ", ttl);
}
/* divider inside a box: ├─ label ──┤ */
void divider(int x, int w, int y, const char *label, int fg)
{
	put(x, y, 0xC3, fg, C_GROUND); put(x + w - 1, y, 0xB4, fg, C_GROUND);
	hline(x + 1, x + w - 2, y, fg);
	if (label && label[0]) txt(x + 2, y, C_DIM, C_GROUND, " %s ", label);
}
/* screen frame: the box between the status bar and the key bar */
void frame(const char *ttl) { box(0, 1, W, H - 2, ttl, C_LINE); }
/* selected row inside the frame */
void selbar(int y)
{
	for (int x = 1; x < W - 1; x++) ba[y * W + x] = (uint8_t)((ba[y * W + x] & 15) | (C_SEL << 4));
	put(1, y, 0xDD, C_ACCENT, C_SEL);	/* ▌ */
}
/* key cap: the digit in reverse, then the label */
int keycap(int x, int y, const char *k, const char *label, int fg)
{
	int n = (int)strlen(k);
	txt(x, y, C_BLACK, C_ACCENT, "%s", k);
	if (label) txt(x + n + 1, y, fg, -1, "%s", label);
	return x + n + 1 + (label ? (int)strlen(label) : 0);
}
/* a selectable row: the selected one gets a bar, an accent edge and accent text */
void item(int x, int y, int w, const char *label, int on, int fg)
{
	if (on) { for (int i = 0; i < w; i++) put(x + i, y, ' ', C_INK, C_SEL); put(x, y, 0xDD, C_ACCENT, C_SEL); put(x + w - 2, y, 0x10, C_ACCENT, C_SEL); }
	txt(x + 2, y, on ? C_ACCENT : fg, -1, "%.*s", w - 4, label);
}
/* horizontal gauge: w cells, filled part solid, the rest faint */
void gauge(int x, int y, int w, int pct, int fg)
{
	int f = (pct * w * 2 + 100) / 200;
	if (f > w) f = w;
	for (int i = 0; i < w; i++) put(x + i, y, i < f ? 0xDB : 0xB0, i < f ? fg : C_FAINT, C_GROUND);
}
/* signal bars ▂▄▆█ (n of 4 lit) */
void sigbars(int x, int y, int n, int fg, int bg)
{
	static const uint8_t g[4] = { 9, 11, 13, 0xDB };
	for (int i = 0; i < 4; i++) put(x + i, y, g[i], i < n ? fg : C_FAINT, bg);
}
/* key bar at the bottom: up to three soft-key labels */
void footer(const char *l, const char *m, const char *r)
{
	fill(H - 1, ' ', C_INK, C_BAR);
	if (l && l[0]) { put(0, H - 1, 0x11, C_ACCENT, C_BAR); txt(1, H - 1, C_INK, C_BAR, "%s", l); }
	if (m && m[0]) txt((W - (int)strlen(m) - 2) / 2, H - 1, C_BLACK, C_ACCENT, " %s ", m);
	if (r && r[0]) { txt(W - 1 - (int)strlen(r), H - 1, C_INK, C_BAR, "%s", r); put(W - 1, H - 1, 0x10, C_ACCENT, C_BAR); }
}

static void flush(void)
{
	if (use_fb) {
		if (theme_drawn != theme) { memset(fc, 0, (size_t)W * H); theme_drawn = theme; }
		for (int i = 0; i < W * H; i++) {
			if (bc[i] == fc[i] && ba[i] == fa[i]) continue;
			fb_cell(i % W, i / W, bc[i], col(ba[i] & 15), col(ba[i] >> 4));
			fc[i] = bc[i]; fa[i] = ba[i];
		}
		fb_sync();
		return;
	}
	/* host terminal: truecolour ANSI, UTF-8 for the box glyphs */
	static char *ob; static size_t cap;
	size_t need = (size_t)W * H * 48 + 64;
	if (cap < need) { ob = realloc(ob, need); cap = need; }
	size_t o = 0;
	int cur = -1;
	for (int y = 0; y < H; y++) {
		int x = 0;
		while (x < W) {
			int i = y * W + x;
			if (bc[i] == fc[i] && ba[i] == fa[i]) { x++; continue; }
			o += (size_t)sprintf(ob + o, "\033[%d;%dH", y + 1, x + 1);
			cur = -1;
			for (; x < W; x++) {
				i = y * W + x;
				if (bc[i] == fc[i] && ba[i] == fa[i]) break;
				if (ba[i] != cur) {
					uint32_t f = col(ba[i] & 15), b = col(ba[i] >> 4);
					o += (size_t)sprintf(ob + o, "\033[38;2;%u;%u;%u;48;2;%u;%u;%um", f >> 16, f >> 8 & 255, f & 255, b >> 16, b >> 8 & 255, b & 255);
					cur = ba[i];
				}
				o += (size_t)sprintf(ob + o, "%s", cp437_utf8(bc[i]));
				fc[i] = bc[i]; fa[i] = ba[i];
			}
		}
	}
	if (o && write(out_fd, ob, o) < 0) { }
}

/* ---- T9 (tables from t9keys.c) ---------------------------------------------- */
static const char *const t9_text[10] = { " 0+", ".,?!-'@1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9" };
static const char *const t9_shell[10] = { " 0+", ".,-/_:=~1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9" };
static const char t9_symbols[] = "*|>&;$\"'()<!?#%+@\\[]{}^`,";


long now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}
int digit_of(int code)
{
	static const short k[10] = { KEY_0, KEY_1, KEY_2, KEY_3, KEY_4, KEY_5, KEY_6, KEY_7, KEY_8, KEY_9 };
	for (int i = 0; i < 10; i++) if (k[i] == code) return i;
	return -1;
}
static void t9_multitap(struct t9 *t, int code, const char *set)
{
	long n = now_ms();
	size_t len = strlen(set);
	if (code == t->last && n - t->ms < TAP_MS && len > 1) { t->idx = (t->idx + 1) % (int)len; t->erase(t->ctx); }
	else t->idx = 0;
	char c = set[t->idx];
	if (t->mode == M_UPPER && c >= 'a' && c <= 'z') c = (char)(c - 'a' + 'A');
	t->put(t->ctx, c);
	t->last = code; t->ms = n;
}
/* returns 1 if the key was a typing key */
int t9_key(struct t9 *t, int code, int val)
{
	int d = digit_of(code);
	if (val == 2) {		/* held: the digit itself */
		if (d >= 0 && t->mode != M_DIGIT && !t->held && code == t->last) {
			t->erase(t->ctx); t->put(t->ctx, (char)('0' + d));
			t->held = 1; t->last = -1;
		}
		return d >= 0;
	}
	if (val != 1) return 0;
	t->held = 0;
	if (d >= 0) {
		if (t->mode == M_DIGIT) { t->put(t->ctx, (char)('0' + d)); t->last = -1; }
		else t9_multitap(t, code, (t->shell ? t9_shell : t9_text)[d]);
		return 1;
	}
	if (code == KEY_KPASTERISK) {
		if (t->mode == M_DIGIT) t->put(t->ctx, '*'); else t9_multitap(t, code, t9_symbols);
		return 1;
	}
	t->last = -1;
	if (code == KEY_NUMERIC_POUND) { t->mode = (t->mode + 1) % M_COUNT; return 1; }
	return 0;
}
const char *t9_label(const struct t9 *t) { return t->mode == M_LOWER ? "abc" : t->mode == M_UPPER ? "ABC" : "123"; }

/* ---- small data: contacts, prefs, battery, call log ------------------------- */
struct contact { char name[24], num[20]; };
#define MAXCON 120
static struct contact con[MAXCON];
static int ncon;
const char *data_dir = DATA_DIR;

char *path(const char *f) { static char b[160]; snprintf(b, sizeof b, "%s/%s", data_dir, f); return b; }

static void load_contacts(void)
{
	FILE *f = fopen(path("contacts.vcf"), "r");
	char l[120], name[24] = "";
	ncon = 0;
	if (!f) return;
	while (fgets(l, sizeof l, f)) {
		l[strcspn(l, "\r\n")] = 0;
		if (!strncmp(l, "BEGIN:VCARD", 11)) name[0] = 0;
		else if (!strncmp(l, "FN:", 3)) snprintf(name, sizeof name, "%s", l + 3);
		else if (!strncmp(l, "TEL", 3) && ncon < MAXCON) {
			char *c = strchr(l, ':');
			if (!c) continue;
			snprintf(con[ncon].name, sizeof con[0].name, "%s", name);
			snprintf(con[ncon].num, sizeof con[0].num, "%s", c + 1);
			ncon++;
		}
	}
	fclose(f);
}
void digits_only(const char *s, char *d, size_t n)
{
	size_t o = 0;
	for (; *s && o + 1 < n; s++) if ((*s >= '0' && *s <= '9') || *s == '+') d[o++] = *s;
	d[o] = 0;
}
const char *name_of(const char *num)
{
	char a[24], b[24];
	digits_only(num, a, sizeof a);
	for (int i = 0; i < ncon; i++) {
		digits_only(con[i].num, b, sizeof b);
		if (!strcmp(a, b) && a[0]) return con[i].name;
	}
	return NULL;
}
/* display: backlight percent and keypad light (sysfs LED class) */
static int bright = 80, keylight = 1;
#define BL_DIR "/sys/class/backlight/ums9117-bl/"
static void apply_display(void)
{
	char b[16];
	int mx = 0;
	FILE *f;
	if (host_mode) return;
	if ((f = fopen(BL_DIR "max_brightness", "r"))) { if (fscanf(f, "%d", &mx) != 1) mx = 0; fclose(f); }
	if (mx > 0 && (f = fopen(BL_DIR "brightness", "w"))) { snprintf(b, sizeof b, "%d", (mx * bright + 50) / 100); fputs(b, f); fclose(f); }
	if ((f = fopen("/sys/class/leds/white:kbd_backlight/brightness", "w"))) { fputs(keylight ? "15" : "0", f); fclose(f); }
}
static void load_prefs(void)
{
	FILE *f = fopen(path("prefs.txt"), "r");
	char l[80];
	if (!f) return;
	while (fgets(l, sizeof l, f)) {
		if (!strncmp(l, "theme=", 6))
			for (int i = 0; i < 3; i++) if (!strncmp(l + 6, accent_name[i], strlen(accent_name[i]))) theme = i;
		if (!strncmp(l, "brightness=", 11)) bright = atoi(l + 11);
		if (!strncmp(l, "keylight=", 9)) keylight = atoi(l + 9);
	}
	fclose(f);
	if (bright < 10 || bright > 100) bright = 80;
}
static void save_prefs(void)
{
	/* keep other keys: rewrite only the theme line */
	char keep[512] = "", l[120];
	FILE *f = fopen(path("prefs.txt"), "r");
	if (f) {
		while (fgets(l, sizeof l, f))
			if (strncmp(l, "theme=", 6) && strncmp(l, "brightness=", 11) && strncmp(l, "keylight=", 9) && strlen(keep) + strlen(l) < sizeof keep) strcat(keep, l);
		fclose(f);
	}
	f = fopen(path("prefs.txt"), "w");
	if (!f) { say("cannot save: %.24s", strerror(errno)); return; }
	fprintf(f, "%stheme=%s\nbrightness=%d\nkeylight=%d\n", keep, accent_name[theme], bright, keylight);
	fclose(f);
}
static int battery(char *st, size_t n)
{
	FILE *f = fopen("/sys/class/power_supply/battery/capacity", "r");
	int cap = -1;
	st[0] = 0;
	if (!f) return -1;
	if (fscanf(f, "%d", &cap) != 1) cap = -1;
	fclose(f);
	f = fopen("/sys/class/power_supply/battery/status", "r");
	if (f) { if (!fgets(st, (int)n, f)) st[0] = 0; fclose(f); st[strcspn(st, "\n")] = 0; }
	return cap;
}

/* call log (our own file, one line per call: dir number epoch seconds) */
struct rec { char dir; char num[24]; long when, dur; };
static struct rec recent[4];
static int nrecent;
static void load_recent(void)
{
	FILE *f = fopen(path("calls.txt"), "r");
	char l[120];
	struct rec r;
	nrecent = 0;
	if (!f) return;
	while (fgets(l, sizeof l, f))
		if (sscanf(l, "%c %23s %ld %ld", &r.dir, r.num, &r.when, &r.dur) == 4) {
			if (nrecent == 4) memmove(recent, recent + 1, 3 * sizeof *recent); else nrecent++;
			recent[nrecent - 1] = r;
		}
	fclose(f);
	for (int i = 0; i < nrecent / 2; i++) { struct rec t = recent[i]; recent[i] = recent[nrecent - 1 - i]; recent[nrecent - 1 - i] = t; }
}
static void log_call(char dir, const char *num, long when, long dur)
{
	FILE *f = fopen(path("calls.txt"), "a");
	if (!f) return;
	fprintf(f, "%c %s %ld %ld\n", dir, num[0] ? num : "?", when, dur);
	fclose(f);
}

/* ---- state ------------------------------------------------------------------ */
enum { S_HOME, S_DIAL, S_CALL, S_MSGS, S_NEWTO, S_CHAT, S_DATA, S_TERM, S_CONTACTS, S_SETTINGS, S_POWER, S_INFO, S_APP };
static int cur_app;
static int ifd_g = -1;
static int scr = S_HOME;
int host_mode;
static int locked, unlock_arm;
struct mstatus ms;
static int batt = -1;
static char batt_st[16];
static char note[40];			/* one-line message at the bottom */
static long note_until;
static char info_name[16];
static int need_exit;

void say(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(note, sizeof note, fmt, ap);
	va_end(ap);
	note_until = now_ms() + 4000;
}

static void goto_screen(int s);

/* dialer */
static char dialbuf[32];
static int dial_sel = -1;
static struct t9 dialt9;
static void dial_put(void *c, char ch) { (void)c; size_t l = strlen(dialbuf); if (l + 1 < sizeof dialbuf) { dialbuf[l] = ch; dialbuf[l + 1] = 0; } }
static void dial_erase(void *c) { (void)c; size_t l = strlen(dialbuf); if (l) dialbuf[l - 1] = 0; }

/* call */
static struct mcall cur;
static int in_call, call_seen, call_dir_in;
static long call_dial_ms, call_epoch;
static int call_conn_known;
static long call_conn_ms;
static char call_num[24];
static int call_muted, call_held, call_dtmf;
static int incoming_pending;

/* messages */
#define MAXSMS 30
static struct msms sm[MAXSMS];
static int nsm = -1;
static char convn[MAXSMS][24];
static int nconv, chat_scroll;
static char chat_num[24];
static char cbuf[161];
static struct t9 chat_t9, to_t9;
static void cb_put(void *c, char ch) { (void)c; size_t l = strlen(cbuf); if (l + 1 < sizeof cbuf) { cbuf[l] = ch; cbuf[l + 1] = 0; } }
static void cb_erase(void *c) { (void)c; size_t l = strlen(cbuf); if (l) cbuf[l - 1] = 0; }
static char tobuf[24];
static void to_put(void *c, char ch) { (void)c; size_t l = strlen(tobuf); if (l + 1 < sizeof tobuf) { tobuf[l] = ch; tobuf[l + 1] = 0; } }
static void to_erase(void *c) { (void)c; size_t l = strlen(tobuf); if (l) tobuf[l - 1] = 0; }

static int sel;			/* generic list selection */
static int home_sel, ctl_sel, act_sel;
/* the home grid: screen, or S_APP + app */
static const struct { const char *name; int scr, app; } home_apps[] = {
	{ "Call", S_DIAL, 0 }, { "Messages", S_MSGS, 0 }, { "Contacts", S_CONTACTS, 0 }, { "Call log", S_APP, A_LOG },
	{ "Apps", S_APP, A_APPS }, { "Files", S_APP, A_FILES }, { "Clock", S_APP, A_CLOCK }, { "Torch", S_APP, A_TORCH },
	{ "Data", S_DATA, 0 }, { "Terminal", S_TERM, 0 }, { "Settings", S_SETTINGS, 0 }, { "Power", S_POWER, 0 },
};
#define NHOME 12	/* D-pad cursors: home grid, call controls, data/power actions */

/* terminal */
#define TL 40
#define TC 64
static char tl[TL][TC];
static int trow, tcol, tesc;	/* tesc: 0 none, 1 saw ESC, 2 in CSI */
static int pty = -1;
static pid_t shell_pid;
static struct t9 term_t9;
static int tshell_dead;
static void tnl(void)
{
	if (++trow == TL) { memmove(tl[0], tl[1], (TL - 1) * TC); memset(tl[TL - 1], 0, TC); trow = TL - 1; }
	tcol = 0;
}
static void tfeed(const char *s, ssize_t n)
{
	for (ssize_t i = 0; i < n; i++) {
		unsigned char c = (unsigned char)s[i];
		if (tesc == 1) { tesc = c == '[' ? 2 : 0; continue; }
		if (tesc == 2) {
			if (c >= 0x40 && c <= 0x7e) {
				tesc = 0;
				if (c == 'K') memset(tl[trow] + tcol, 0, (size_t)(TC - tcol));
			}
			continue;
		}
		if (c == 27) tesc = 1;
		else if (c == '\n') tnl();
		else if (c == '\r') tcol = 0;
		else if (c == '\b') { if (tcol) tcol--; }
		else if (c == '\t') { tcol = (tcol + 8) & ~7; if (tcol >= TC) tcol = TC - 1; }
		else if (c >= 32 && c < 127) {
			if (tcol >= W - 1) tnl();
			tl[trow][tcol++] = (char)c;
		}
	}
}
static void term_put(void *c, char ch) { (void)c; if (pty >= 0 && write(pty, &ch, 1) < 0) { } }
static void term_erase(void *c) { term_put(c, 0x7f); }
static void tsend(const char *s) { if (pty >= 0 && write(pty, s, strlen(s)) < 0) { } }

static void shell_start(void)
{
	if (pty >= 0) return;
	int m = posix_openpt(O_RDWR | O_NOCTTY);
	if (m < 0 || grantpt(m) < 0 || unlockpt(m) < 0) { say("pty failed"); return; }
	char *sn = ptsname(m);
	struct winsize ws = { .ws_row = (unsigned short)(H - 3), .ws_col = (unsigned short)(W - 1) };
	ioctl(m, TIOCSWINSZ, &ws);
	pid_t p = fork();
	if (p == 0) {
		setsid();
		int s = open(sn, O_RDWR);
		ioctl(s, TIOCSCTTY, 0);
		dup2(s, 0); dup2(s, 1); dup2(s, 2);
		if (s > 2) close(s);
		close(m);
		setenv("TERM", "dumb", 1);
		setenv("PS1", "# ", 1);
		const char *sh = getenv("WTUI_SHELL");
		execl(sh ? sh : "/bin/sh", "sh", (char *)NULL);
		_exit(127);
	}
	pty = m; shell_pid = p; tshell_dead = 0;
	memset(tl, 0, sizeof tl); trow = tcol = tesc = 0;
}

/* ---- status polling ----------------------------------------------------------- */
static struct mcall calls[3];
static int ncalls;

/* the phone has no clock battery: take the time from the network once
 * (AT+CCLK? answers local time, "yy/mm/dd,hh:mm:ss"; TZ is set by getty-loop) */
static void network_time(void)
{
	char o[96];
	struct tm t = { 0 };
	const char *p;
	if (host_mode || time(NULL) > 1700000000 || modem_raw("AT+CCLK?", o, sizeof o, 2000) < 0 || !(p = strstr(o, "+CCLK:"))) return;
	if (sscanf(p, "+CCLK: \"%d/%d/%d,%d:%d:%d", &t.tm_year, &t.tm_mon, &t.tm_mday, &t.tm_hour, &t.tm_min, &t.tm_sec) != 6 || t.tm_year < 24) return;
	t.tm_year += 100; t.tm_mon -= 1; t.tm_isdst = -1;
	struct timespec ts = { .tv_sec = mktime(&t) };
	if (ts.tv_sec > 1700000000) clock_settime(CLOCK_REALTIME, &ts);
}
static void refresh_status(void)
{
	modem_status(&ms);
	batt = battery(batt_st, sizeof batt_st);
	if (ms.up && (ms.creg == 1 || ms.creg == 5)) network_time();
}
static void poll_calls(void)
{
	ncalls = ms.up ? modem_calls(calls, 3) : -1;
}

static int bars(void) { return ms.csq < 0 || ms.csq > 31 ? 0 : ms.csq == 0 ? 0 : ms.csq < 8 ? 1 : ms.csq < 14 ? 2 : ms.csq < 20 ? 3 : 4; }
/* 27.007 <AcT>: 0 GSM, 1 GSM compact, 2 UTRAN, 3 GSM w/EGPRS, 4-6 UTRAN HSPA, 7 E-UTRAN */
static const char *act_name(int a) { return a == 0 || a == 1 ? "GSM" : a == 3 ? "EDGE" : a == 2 || a == 4 || a == 5 || a == 6 ? "3G" : a == 7 ? "LTE" : ""; }
static const char *reg_name(int r) { return r == 0 ? "not registered" : r == 1 ? "registered" : r == 2 ? "searching" : r == 3 ? "denied" : r == 5 ? "roaming" : "unknown"; }


/* ---- calls ------------------------------------------------------------------- */
static void call_begin(const char *num, int incoming)
{
	snprintf(call_num, sizeof call_num, "%s", num);
	in_call = 1; call_seen = 0; call_dir_in = incoming; call_conn_known = 0;
	call_dial_ms = now_ms(); call_epoch = time(NULL);
	call_muted = call_held = call_dtmf = 0; ctl_sel = 0;
	incoming_pending = 0;
	memset(&cur, 0, sizeof cur);
	scr = S_CALL;
}
static void call_end(const char *why)
{
	long dur = call_conn_known ? (now_ms() - call_conn_ms) / 1000 : 0;
	if (in_call) log_call(call_dir_in ? (call_conn_known ? 'i' : 'm') : 'o', call_num, call_epoch, dur);
	in_call = 0;
	say("%s", why);
	scr = S_HOME;
}
static void call_tick(void)
{
	poll_calls();
	if (ncalls > 0) {
		cur = calls[0];
		call_seen = 1;
		if (cur.num[0]) snprintf(call_num, sizeof call_num, "%s", cur.num);
		if (cur.stat == 0 && !call_conn_known) { call_conn_known = 1; call_conn_ms = now_ms(); }
	} else if (ncalls == 0 && (call_seen || now_ms() - call_dial_ms > 8000)) {
		char w[48]; long d = call_conn_known ? (now_ms() - call_conn_ms) / 1000 : 0;
		if (call_conn_known) snprintf(w, sizeof w, "call ended %ld:%02ld", d / 60, d % 60);
		else snprintf(w, sizeof w, call_seen ? "call ended" : "call did not start");
		call_end(w);
	} else if (ncalls < 0 && !ms.up) call_end("modem stopped");
}
static void check_incoming(void)
{
	if (in_call || !ms.up) return;
	poll_calls();
	for (int i = 0; i < ncalls; i++)
		if (calls[i].stat == 4 || calls[i].stat == 5) { call_begin(calls[i].num, 1); cur = calls[i]; call_seen = 1; return; }
}

static int confirm;
/* ---- screens: drawing ---------------------------------------------------------- */
static const char *const big[10][5] = {
	{ "###", "# #", "# #", "# #", "###" }, { " # ", "## ", " # ", " # ", "###" }, { "###", "  #", "###", "#  ", "###" },
	{ "###", "  #", "###", "  #", "###" }, { "# #", "# #", "###", "  #", "  #" }, { "###", "#  ", "###", "  #", "###" },
	{ "###", "#  ", "###", "# #", "###" }, { "###", "  #", "  #", "  #", "  #" }, { "###", "# #", "###", "# #", "###" },
	{ "###", "# #", "###", "  #", "###" },
};
/* block digits (3x5 cells each) with a shaded drop shadow, centred */
void bigtext(int y, int fg, const char *s)
{
	int w = 0;
	for (const char *p = s; *p; p++) w += (*p == ':' ? 1 : 3) + 1;
	int x0 = (W - w + 1) / 2;
	for (int pass = 0; pass < 2; pass++) {
		int x = x0 + (pass ? 0 : 1), yy = y + (pass ? 0 : 1);
		uint8_t g = pass ? 0xDB : 0xB1;
		int c = pass ? fg : C_FAINT;
		for (const char *p = s; *p; p++) {
			if (*p == ':') {
				if (pass || bc[(yy + 1) * W + x] == ' ') put(x, yy + 1, pass ? 0xFE : ' ', c, C_GROUND);
				if (pass || bc[(yy + 3) * W + x] == ' ') put(x, yy + 3, pass ? 0xFE : ' ', c, C_GROUND);
				x += 2; continue;
			}
			for (int r = 0; r < 5; r++)
				for (int k = 0; k < 3; k++)
					if (big[*p - '0'][r][k] == '#') put(x + k, yy + r, g, c, C_GROUND);
			x += 4;
		}
	}
}
void clock_str(char *tm, size_t n, const char *f) { time_t t = time(NULL); strftime(tm, n, f, localtime(&t)); }

/* status bar: [ TITLE ]> ............ ▂▄▆█ GSM  ϟ 18%  03:10 */
void status_title(const char *l)
{
	char tm[8], b[16];
	clock_str(tm, sizeof tm, "%H:%M");
	fill(0, ' ', C_INK, C_BAR);
	int n = (int)strlen(l);
	if (n > 16) n = 16;
	txt(0, 0, C_BLACK, C_ACCENT, " %.*s ", n, l);
	put(n + 2, 0, 5, C_ACCENT, C_BAR);
	int x = W - 1 - 5;
	txt(x, 0, C_INK, C_BAR, "%s", tm);
	if (batt >= 0) {
		snprintf(b, sizeof b, "%d%%", batt);
		x -= (int)strlen(b) + 2;
		int chg = batt_st[0] == 'C', c = batt < 15 && !chg ? C_DANGER : chg ? C_OK : C_INK;
		txt(x, 0, c, C_BAR, "%s", b);
		if (chg) put(x - 1, 0, 15, C_OK, C_BAR);
		x -= chg ? 2 : 1;
	}
	if (ms.up) {
		const char *a = act_name(ms.act);
		x -= (int)strlen(a) + 1;
		txt(x, 0, C_DIM, C_BAR, "%s", a);
		x -= 5;
		sigbars(x, 0, bars(), C_ACCENT, C_BAR);
	} else txt(x - 9, 0, C_DANGER, C_BAR, "no modem");
}
void notice(void)
{
	if (note[0] && now_ms() < note_until) txt(2, H - 3, C_FROST, C_GROUND, "%s %.*s", G_RIGHT, W - 6, note);
	else note[0] = 0;
}
static void draw_info(const char *msg)
{
	status_title(info_name);
	frame(info_name);
	txt(2, 3, C_INK, C_GROUND, "%s", msg);
	txt(2, 5, C_DIM, C_GROUND, "Not in this build.");
	footer("", "", "Back");
}

/* a "label   value" line inside a box */
void kv(int y, const char *k, int vc, const char *fmt, ...)
{
	char s[64];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s, sizeof s, fmt, ap);
	va_end(ap);
	txt(2, y, C_DIM, C_GROUND, "%s", k);
	txt(12, y, vc, C_GROUND, "%.*s", W - 14, s);
}
void dotstate(int x, int y, int ok, const char *s)	/* ● state */
{
	put(x, y, 7, ok > 0 ? C_OK : ok == 0 ? C_DANGER : C_DIM, C_GROUND);
	txt(x + 2, y, C_INK, C_GROUND, "%s", s);
}

static void draw_home(void)
{
	char tm[8], dt[40];
	clock_str(tm, sizeof tm, "%H:%M");
	clock_str(dt, sizeof dt, "%a %d %b");
	status_title(ms.up ? (ms.oper[0] ? ms.oper : "searching") : "WeaverOS");
	box(0, 1, W, 10, dt, C_LINE);
	bigtext(3, C_ACCENT, tm);
	{
		char l[40];
		snprintf(l, sizeof l, "%s", !ms.up ? "modem off" : ms.creg == 1 || ms.creg == 5 ? (ms.oper[0] ? ms.oper : "registered") : reg_name(ms.creg));
		int x = (W - (int)strlen(l) - 2) / 2;
		dotstate(x, 9, !ms.up ? 0 : ms.creg == 1 || ms.creg == 5 ? 1 : -1, l);
	}
	box(0, 11, W, 6, "status", C_LINE);
	txt(2, 12, C_DIM, C_GROUND, "signal");
	sigbars(10, 12, bars(), C_ACCENT, C_GROUND);
	if (ms.up && ms.csq >= 0 && ms.csq <= 31) txt(15, 12, C_INK, C_GROUND, "%d dBm  %s", -113 + 2 * ms.csq, act_name(ms.act));
	else txt(15, 12, C_DIM, C_GROUND, "--");
	txt(2, 13, C_DIM, C_GROUND, "battery");
	if (batt >= 0) {
		int chg = batt_st[0] == 'C';
		gauge(10, 13, 16, batt, batt < 15 && !chg ? C_DANGER : chg ? C_OK : C_ACCENT);
		txt(27, 13, C_INK, C_GROUND, "%3d%%", batt);
		if (chg) { put(32, 13, 15, C_OK, C_GROUND); txt(33, 13, C_OK, C_GROUND, "chg"); }
	} else txt(10, 13, C_DIM, C_GROUND, "n/a");
	txt(2, 14, C_DIM, C_GROUND, "sim");
	dotstate(10, 14, ms.sim == 1 ? 1 : ms.sim == 0 ? 0 : -1, ms.sim == 1 ? "ready" : ms.sim == 0 ? "not ready" : "--");
	txt(2, 15, C_DIM, C_GROUND, "data");
	dotstate(10, 15, ms.cgatt == 1 ? 1 : ms.cgatt == 0 ? 0 : -1, ms.cgatt == 1 ? "on" : ms.cgatt == 0 ? "off" : "--");
	box(0, 17, W, 14 - (H < 32), "apps", C_LINE);
	for (int i = 0; i < NHOME; i++)
		item((i % 2) ? W / 2 : 2, 18 + (i / 2) * 2, W / 2 - 2, home_apps[i].name, i == home_sel, C_INK);
	notice();
	footer("Menu", "Open", "Lock");
}

static void contact_matches(int *idx, int *n, int max)
{
	char d[32], c[24];
	*n = 0;
	digits_only(dialbuf, d, sizeof d);
	if (!d[0]) return;
	for (int i = 0; i < ncon && *n < max; i++) {
		digits_only(con[i].num, c, sizeof c);
		if (strstr(c, d)) idx[(*n)++] = i;
	}
}
/* input line: ❯ text█ */
void inputline(int y, const char *s, int max)
{
	int l = (int)strlen(s);
	txt(2, y, C_ACCENT, C_GROUND, "%s", G_RIGHT);
	txt(4, y, C_INK, C_GROUND, "%s", l > max ? s + l - max : s);
	put(4 + (l > max ? max : l), y, 0xDB, C_ACCENT, C_GROUND);
}
static void draw_dial(void)
{
	status_title("CALL");
	frame("dial");
	txt(2, 3, C_DIM, C_GROUND, "number");
	inputline(4, dialbuf, W - 8);
	divider(0, W, 6, "recent", C_LINE);
	for (int i = 0; i < nrecent; i++) {
		const char *nm = name_of(recent[i].num);
		char tm[16];
		time_t w = recent[i].when;
		strftime(tm, sizeof tm, "%d/%m %H:%M", localtime(&w));
		int c = recent[i].dir == 'm' ? C_DANGER : recent[i].dir == 'i' ? C_OK : C_FROST;
		txt(3, 7 + i, i == dial_sel ? C_ACCENT : C_INK, C_GROUND, "%-14.14s", nm ? nm : recent[i].num);
		txt(18, 7 + i, c, C_GROUND, "%s", recent[i].dir == 'o' ? "out" : recent[i].dir == 'i' ? "in " : "mis");
		txt(23, 7 + i, C_DIM, C_GROUND, "%s", tm);
		if (i == dial_sel) selbar(7 + i);
	}
	if (!nrecent) txt(3, 7, C_DIM, C_GROUND, "no calls yet");
	int idx[3], n;
	contact_matches(idx, &n, 3);
	divider(0, W, 12, "contacts", C_LINE);
	for (int i = 0; i < n; i++) { txt(3, 13 + i, C_INK, C_GROUND, "%-14.14s", con[idx[i]].name); txt(18, 13 + i, C_DIM, C_GROUND, "%s", con[idx[i]].num); }
	if (!n) txt(3, 13, C_DIM, C_GROUND, dialbuf[0] ? "no match" : "type digits to search");
	if (!ms.up) txt(2, 17, C_DANGER, C_GROUND, "modem not running");
	notice();
	footer("Call", "Del", "Back");
}

static void draw_call(void)
{
	const char *nm = name_of(call_num);
	const char *st = !call_seen ? "dialling" : cur.stat == 0 ? (call_held ? "on hold" : "connected") : cur.stat == 1 ? "held" : cur.stat == 2 ? "dialling" : cur.stat == 3 ? "ringing" : "incoming call";
	int incoming = cur.stat >= 4 && call_seen;
	status_title(incoming ? "INCOMING" : "IN CALL");
	frame(incoming ? "incoming" : "call");
	txt(2, 3, C_INK, C_GROUND, "%.*s", W - 4, nm ? nm : call_num[0] ? call_num : "unknown");
	if (nm) txt(2, 4, C_DIM, C_GROUND, "%s", call_num);
	if (call_conn_known) {
		long d = (now_ms() - call_conn_ms) / 1000;
		char t[24];
		snprintf(t, sizeof t, "%02ld:%02ld", d / 60, d % 60);
		bigtext(6, C_OK, t);
	} else {
		static const char spin[] = "|/-\\";
		txt(2, 8, C_ACCENT, C_GROUND, "%c", spin[(now_ms() / 1000) % 4]);
	}
	dotstate(2, 12, cur.stat == 0 && call_seen ? 1 : -1, st);
	divider(0, W, 13, incoming ? "answer?" : "controls", C_LINE);
	if (incoming) {
		keycap(3, 15, " OK ", "answer", C_INK);
		keycap(3, 17, " Red ", "reject", C_INK);
	} else {
		char b[32];
		snprintf(b, sizeof b, "Mute       %s", call_muted ? "on" : "off");
		item(2, 15, W - 4, b, ctl_sel == 0, C_INK);
		item(2, 17, W - 4, "Speaker    not yet", ctl_sel == 1, C_DIM);
		snprintf(b, sizeof b, "Hold       %s", call_held ? "on" : "off");
		item(2, 19, W - 4, b, ctl_sel == 2, C_INK);
		snprintf(b, sizeof b, "Keypad     %s", call_dtmf ? "on" : "off");
		item(2, 21, W - 4, b, ctl_sel == 3, C_INK);
		if (call_dtmf) txt(3, 23, C_DIM, C_GROUND, "0-9 * # send tones, Del closes");
		txt(3, 25, C_DIM, C_GROUND, "red key ends the call");
	}
	notice();
	footer("", incoming ? "Answer" : "Select", incoming ? "Reject" : "");
}

static void load_sms(void)
{
	nsm = ms.up ? modem_sms_list(sm, MAXSMS) : -1;
	nconv = 0;
	for (int i = nsm - 1; i >= 0; i--) {
		int j;
		for (j = 0; j < nconv; j++) if (!strcmp(convn[j], sm[i].num)) break;
		if (j == nconv) snprintf(convn[nconv++], sizeof convn[0], "%s", sm[i].num);
	}
	if (nsm < 0) say("sms: %s", ms.up ? modem_err() : "modem not running");
}
static void draw_msgs(void)
{
	status_title("MESSAGES");
	frame("inbox");
	if (nsm < 0) txt(2, 3, C_DANGER, C_GROUND, ms.up ? "cannot read messages" : "modem not running");
	else if (!nconv) txt(2, 3, C_DIM, C_GROUND, "no messages");
	for (int i = 0; i < nconv && 2 + i * 3 + 1 < H - 3; i++) {
		const char *nm = name_of(convn[i]);
		int last = -1, cnt = 0;
		for (int k = 0; k < nsm; k++) if (!strcmp(sm[k].num, convn[i])) { last = k; cnt++; }
		int y = 2 + i * 3;
		txt(3, y, i == sel ? C_ACCENT : C_INK, C_GROUND, "%-24.24s", nm ? nm : convn[i]);
		rtxt(y, C_DIM, C_GROUND, "%d ", cnt);
		if (last >= 0) txt(3, y + 1, C_DIM, C_GROUND, "%.*s", W - 5, sm[last].text);
		if (i == sel) { selbar(y); selbar(y + 1); }
	}
	notice();
	footer("New", "Open", "Back");
}
static void draw_newto(void)
{
	status_title("NEW MESSAGE");
	frame("to");
	txt(2, 3, C_DIM, C_GROUND, "number");
	inputline(5, tobuf, W - 8);
	footer("Del", "OK", "Back");
}
static int wrap_lines(const char *t, int w, int (*emit)(const char *, int, void *), void *u)
{
	int n = 0, len = (int)strlen(t), p = 0;
	if (!len) return emit(t, 0, u);
	while (p < len) {
		int l = len - p < w ? len - p : w;
		if (p + l < len) { int s = l; while (s > 0 && t[p + s] != ' ') s--; if (s > 0) l = s; }
		n += emit(t + p, l, u);
		p += l;
		while (p < len && t[p] == ' ') p++;
	}
	return n;
}
struct cl { int mine; int y0, y1, n; };	/* count / draw lines */
static int chat_count_emit(const char *s, int l, void *u) { (void)s; (void)l; ((struct cl *)u)->n++; return 1; }
static int chat_draw_emit(const char *s, int l, void *u)
{
	struct cl *c = u;
	int y = c->y0 + c->n - c->y1;	/* c->y1 holds the first visible line index */
	c->n++;
	if (y < 2 || y >= H - 6) return 1;
	if (c->mine) { txt(W - 3 - l, y, C_BLACK, C_ACCENT, "%.*s", l, s); put(W - 4 - l, y, ' ', C_BLACK, C_ACCENT); put(W - 3, y, ' ', C_BLACK, C_ACCENT); }
	else { put(2, y, ' ', C_INK, C_SEL); txt(3, y, C_INK, C_SEL, "%.*s", l, s); put(3 + l, y, ' ', C_INK, C_SEL); }
	return 1;
}
static void draw_chat(void)
{
	const char *nm = name_of(chat_num);
	status_title("MESSAGES");
	frame(nm ? nm : chat_num);
	int total = 0, w = W - 10;
	struct cl c = { 0, 0, 0, 0 };
	for (int i = 0; i < nsm; i++) if (!strcmp(sm[i].num, chat_num)) { c.n = 0; wrap_lines(sm[i].text, w, chat_count_emit, &c); total += c.n + 1; }
	int vis = H - 8, first = total - vis - chat_scroll;
	if (first < 0) first = 0;
	c.n = 0; c.y0 = 2;
	c.y1 = first;
	for (int i = 0; i < nsm; i++) if (!strcmp(sm[i].num, chat_num)) { c.mine = sm[i].mine; wrap_lines(sm[i].text, w, chat_draw_emit, &c); c.n++; }
	if (!total) txt(2, 3, C_DIM, C_GROUND, "no messages yet");
	divider(0, W, H - 6, "write", C_LINE);
	inputline(H - 5, cbuf, W - 8);
	txt(2, H - 3, C_BLACK, C_FROST, " %s ", t9_label(&chat_t9));
	txt(8, H - 3, C_DIM, C_GROUND, "%d/160", (int)strlen(cbuf));
	if (note[0] && now_ms() < note_until) rtxt(H - 3, C_FROST, C_GROUND, "%s ", note);
	footer("Del", "Send", "Back");
}

static const char *toggle_state(void) { return ms.cgatt == 1 ? "attached" : ms.cgatt == 0 ? "detached" : "unknown"; }
static void draw_data(void)
{
	status_title("DATA");
	frame("network");
	if (!ms.up) { txt(2, 3, C_DANGER, C_GROUND, "modem not running"); txt(2, 4, C_DIM, C_GROUND, "phoned start  (or mocord :4750)"); footer("", "", "Back"); return; }
	kv(3, "operator", C_INK, "%s", ms.oper[0] ? ms.oper : "-");
	kv(4, "radio", C_INK, "%s", ms.act >= 0 ? act_name(ms.act) : "-");
	txt(2, 5, C_DIM, C_GROUND, "signal");
	if (ms.csq >= 0 && ms.csq <= 31) { gauge(12, 5, 12, ms.csq * 100 / 31, C_ACCENT); txt(25, 5, C_INK, C_GROUND, "%d dBm", -113 + 2 * ms.csq); }
	else txt(12, 5, C_DIM, C_GROUND, "unknown");
	kv(6, "voice", ms.creg == 1 || ms.creg == 5 ? C_OK : C_WARN, "%s", reg_name(ms.creg));
	kv(7, "packet", ms.cgreg == 1 || ms.cgreg == 5 ? C_OK : C_WARN, "%s", reg_name(ms.cgreg));
	kv(8, "attach", ms.cgatt == 1 ? C_OK : C_DIM, "%s", toggle_state());
	kv(9, "APN", C_INK, "%s", ms.apn[0] ? ms.apn : "-");
	divider(0, W, 11, "actions", C_LINE);
	item(2, 13, W - 4, ms.cgatt == 1 ? "Mobile data  on" : "Mobile data  off", act_sel == 0, C_INK);
	item(2, 15, W - 4, "Edit APN     not yet", act_sel == 1, C_DIM);
	item(2, 17, W - 4, "Share to PC  not yet", act_sel == 2, C_DIM);
	notice();
	footer("", "Select", "Back");
}

/* what the keys type, for the T9 helper line: the letters of the key being
 * tapped with the current one highlighted, else the mode and hints */
static void t9_hint(int y, const struct t9 *t)
{
	fill(y, ' ', C_DIM, C_BAR);
	txt(0, y, C_BLACK, C_FROST, " %s ", t9_label(t));
	int x = 6;
	int d = t->last >= 0 ? digit_of(t->last) : -1;
	const char *set = d >= 0 ? (t->shell ? t9_shell : t9_text)[d] : t->last == KEY_KPASTERISK ? t9_symbols : NULL;
	if (set && t->mode != M_DIGIT && now_ms() - t->ms < TAP_MS) {
		for (int i = 0; set[i] && x < W - 1; i++) {
			char ch = set[i];
			if (t->mode == M_UPPER && ch >= 'a' && ch <= 'z') ch = (char)(ch - 'a' + 'A');
			if (i == t->idx) put(x, y, (uint8_t)ch, C_BLACK, C_ACCENT);
			else put(x, y, (uint8_t)ch, C_INK, C_BAR);
			x += 2;
		}
	} else txt(x, y, C_DIM, C_BAR, "# mode  * symbols  hold=digit");
}

static void draw_term(void)
{
	char r[24];
	snprintf(r, sizeof r, "%s", tshell_dead ? "exited" : "sh");
	status_title(tshell_dead ? "SHELL exited" : "SHELL");
	int vis = H - 3, first = trow - (vis - 1);
	if (first < 0) first = 0;
	for (int i = 0; i < vis && first + i <= trow; i++) {
		const char *l = tl[first + i];
		int pr = l[0] == '#' && l[1] == ' ';
		if (pr) { txt(0, 1 + i, C_ACCENT, C_GROUND, "#"); txt(2, 1 + i, C_INK, C_GROUND, "%.*s", W - 2, l + 2); }
		else txt(0, 1 + i, C_OK, C_GROUND, "%.*s", W, l);
	}
	int cy = 1 + trow - first;
	if (cy < H - 2 && tcol < W) put(tcol, cy, 0xDB, C_ACCENT, C_GROUND);
	t9_hint(H - 2, &term_t9);
	fill(H - 1, ' ', C_INK, C_BAR);
	int x = keycap(0, H - 1, "L", "del", C_INK) + 1;
	x = keycap(x, H - 1, "OK", "enter", C_INK) + 1;
	x = keycap(x, H - 1, "Call", "tab", C_INK) + 1;
	keycap(x, H - 1, "R", "home", C_INK);
}

static void draw_contacts(void)
{
	status_title("CONTACTS");
	frame(ncon ? "" : "contacts");
	if (ncon) { char t[16]; snprintf(t, sizeof t, " %d ", ncon); txt(2, 1, C_ACCENT, C_GROUND, " contacts "); txt(12, 1, C_DIM, C_GROUND, "%s", t); }
	if (!ncon) { txt(2, 3, C_DIM, C_GROUND, "no contacts"); txt(2, 4, C_DIM, C_GROUND, "%.*s", W - 4, path("contacts.vcf")); }
	int vis = H - 5, first = sel >= vis ? sel - vis + 1 : 0;
	for (int i = 0; i < vis && first + i < ncon; i++) {
		int k = first + i;
		txt(3, 2 + i, k == sel ? C_ACCENT : C_INK, C_GROUND, "%-16.16s", con[k].name);
		txt(20, 2 + i, C_DIM, C_GROUND, "%.18s", con[k].num);
		if (k == sel) selbar(2 + i);
	}
	footer("Call", "", "Back");
}
static void draw_settings(void)
{
	char b[32];
	status_title("SETTINGS");
	frame("settings");
	snprintf(b, sizeof b, "Accent      %s %s %s", G_LEFT, accent_name[theme], G_RIGHT);
	item(2, 3, W - 4, b, sel == 0, C_INK);
	for (int k = 0; k < 3; k++) put(W - 6 + k, 3, 0xDB, C_A0 + theme, sel == 0 ? C_SEL : C_GROUND);
	item(2, 5, W - 4, "Brightness", sel == 1, C_INK);
	gauge(15, 5, 14, bright, C_ACCENT);
	txt(30, 5, C_INK, -1, "%3d%%", bright);
	snprintf(b, sizeof b, "Keypad light  %s", keylight ? "on" : "off");
	item(2, 7, W - 4, b, sel == 2, C_INK);
	divider(0, W, 10, "preview", C_LINE);
	keycap(3, 12, " OK ", "key cap", C_INK);
	sigbars(3, 14, 3, C_ACCENT, C_GROUND);
	gauge(9, 14, 12, 60, C_ACCENT);
	txt(2, 17, C_DIM, C_GROUND, "%s %s change, OK saves", G_LEFT, G_RIGHT);
	notice();
	footer("", "Save", "Back");
}
static void draw_power(void)
{
	status_title("POWER");
	frame("power");
	item(2, 3, W - 4, confirm == 1 ? "Reboot     press OK again" : "Reboot", act_sel == 0, confirm == 1 ? C_WARN : C_INK);
	item(2, 5, W - 4, confirm == 2 ? "Power off  press OK again" : "Power off", act_sel == 1, confirm == 2 ? C_WARN : C_INK);
	txt(2, 8, C_DIM, C_GROUND, "OK twice to confirm");
	notice();
	footer("", "", "Back");
}
static void draw_locked(void)
{
	char tm[8], dt[40];
	clock_str(tm, sizeof tm, "%H:%M");
	clock_str(dt, sizeof dt, "%A %d %B");
	status_title("LOCKED");
	bigtext(9, C_ACCENT, tm);
	txt((W - (int)strlen(dt)) / 2, 16, C_DIM, C_GROUND, "%s", dt);
	box(6, 20, W - 12, 5, "", C_LINE);
	if (unlock_arm) { txt(10, 22, C_INK, C_GROUND, "now press"); txt(20, 22, C_BLACK, C_ACCENT, " * "); }
	else { txt(9, 22, C_INK, C_GROUND, "unlock:"); txt(17, 22, C_BLACK, C_ACCENT, " L "); txt(21, 22, C_INK, C_GROUND, "then"); txt(26, 22, C_BLACK, C_ACCENT, " * "); }
}

static void draw(void)
{
	clear_grid();
	if (locked) { draw_locked(); flush(); return; }
	switch (scr) {
	case S_HOME: draw_home(); break;
	case S_DIAL: draw_dial(); break;
	case S_CALL: draw_call(); break;
	case S_MSGS: draw_msgs(); break;
	case S_NEWTO: draw_newto(); break;
	case S_CHAT: draw_chat(); break;
	case S_DATA: draw_data(); break;
	case S_TERM: draw_term(); break;
	case S_CONTACTS: draw_contacts(); break;
	case S_SETTINGS: draw_settings(); break;
	case S_POWER: draw_power(); break;
	case S_APP: apps_draw(cur_app); break;
	default: draw_info(""); break;
	}
	flush();
}

/* ---- keys ---------------------------------------------------------------------- */
static void goto_screen(int s)
{
	scr = s; sel = 0; confirm = 0; act_sel = 0;
	if (s == S_DIAL) { load_recent(); dial_sel = -1; dialbuf[0] = 0; dialt9.last = -1; }
	if (s == S_MSGS) { refresh_status(); load_sms(); }
	if (s == S_NEWTO) { tobuf[0] = 0; to_t9.last = -1; }
	if (s == S_CHAT) { cbuf[0] = 0; chat_scroll = 0; chat_t9.last = -1; }
	if (s == S_DATA) refresh_status();
	if (s == S_TERM) { shell_start(); }
	if (s == S_CONTACTS || s == S_DIAL) load_contacts();
}
void go_home(void) { scr = S_HOME; }
int run_external(char *const argv[])
{
	if (host_mode) { say("(host: would run %.20s)", argv[0]); return 0; }
	if (access(argv[0], X_OK)) { say("missing %.26s", argv[0]); return -1; }
	ioctl(ifd_g, EVIOCGRAB, 0);
	pid_t p = fork();
	if (p == 0) { setsid(); execv(argv[0], argv); _exit(127); }
	int st = 0;
	if (p > 0) while (waitpid(p, &st, 0) < 0 && errno == EINTR) { }
	/* keys pressed for the other program stay with it */
	struct input_event ev[16];
	int fl = fcntl(ifd_g, F_GETFL);
	fcntl(ifd_g, F_SETFL, fl | O_NONBLOCK);
	while (read(ifd_g, ev, sizeof ev) > 0) { }
	fcntl(ifd_g, F_SETFL, fl);
	ioctl(ifd_g, EVIOCGRAB, 1);
	fb_retake();
	memset(fc, 0, (size_t)W * H);	/* repaint everything */
	apply_display();
	return p > 0 && WIFEXITED(st) ? WEXITSTATUS(st) : -1;
}
void dial_number(const char *num) { goto_screen(S_DIAL); snprintf(dialbuf, sizeof dialbuf, "%s", num); }

static void do_dial(const char *num)
{
	if (!num[0]) return;
	if (!ms.up) { say("modem not running"); return; }
	if (modem_dial(num) < 0) { say("dial failed: %.24s", modem_err()); return; }
	call_begin(num, 0);
	call_tick();
}

static void open_home_item(int i)
{
	if (home_apps[i].scr == S_APP) { cur_app = home_apps[i].app; scr = S_APP; sel = 0; apps_enter(cur_app); }
	else goto_screen(home_apps[i].scr);
}
static void key_home(int code)
{
	/* digits jump to the first ten entries (1..9, 0 = the tenth) */
	int d = digit_of(code);
	if (d >= 0) { home_sel = d == 0 ? 9 : d - 1; open_home_item(home_sel); return; }
	if (code == KEY_UP) home_sel = (home_sel + NHOME - 2) % NHOME;
	else if (code == KEY_DOWN) home_sel = (home_sel + 2) % NHOME;
	else if (code == KEY_LEFT || code == KEY_RIGHT) home_sel ^= 1;
	else if (code == KEY_ENTER) open_home_item(home_sel);
	else if (code == KEY_TAB) goto_screen(S_DIAL);
	else if (code == KEY_BACKSPACE) goto_screen(S_SETTINGS);	/* Menu */
	else if (code == KEY_SPACE) { locked = 1; unlock_arm = 0; }
}

static void key_dial(int code, int val)
{
	if (val == 2 && code == KEY_0) { if (dialbuf[0] && dialbuf[strlen(dialbuf) - 1] == '0') dialbuf[strlen(dialbuf) - 1] = '+'; return; }
	if (val != 1) return;
	int d = digit_of(code);
	if (d >= 0) { dial_put(NULL, (char)('0' + d)); dial_sel = -1; }
	else if (code == KEY_KPASTERISK) dial_put(NULL, '*');
	else if (code == KEY_NUMERIC_POUND) dial_put(NULL, '#');
	else if (code == KEY_BACKSPACE) dial_erase(NULL);
	else if (code == KEY_UP && nrecent) { dial_sel = dial_sel < 0 ? 0 : (dial_sel + nrecent - 1) % nrecent; snprintf(dialbuf, sizeof dialbuf, "%s", recent[dial_sel].num); }
	else if (code == KEY_DOWN && nrecent) { dial_sel = (dial_sel + 1) % nrecent; snprintf(dialbuf, sizeof dialbuf, "%s", recent[dial_sel].num); }
	else if (code == KEY_TAB || code == KEY_ENTER) do_dial(dialbuf);
	else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
}

static void key_call(int code, int val)
{
	if (val != 1) return;
	int incoming = call_seen && cur.stat >= 4;
	char c[24];
	if (code == KEY_ESC) { modem_hangup(); call_tick(); if (in_call) call_end("call ended"); return; }
	if (incoming && (code == KEY_TAB || code == KEY_ENTER)) { if (modem_answer() < 0) say("answer failed"); call_tick(); return; }
	if (incoming) return;
	int d = digit_of(code);
	if (call_dtmf && (d >= 0 || code == KEY_KPASTERISK || code == KEY_NUMERIC_POUND)) {
		snprintf(c, sizeof c, "AT+VTS=%c", d >= 0 ? '0' + d : code == KEY_KPASTERISK ? '*' : '#');
		if (modem_raw(c, c, sizeof c, 2000) < 0) say("tone failed");
		return;
	}
	if (call_dtmf && code == KEY_BACKSPACE) { call_dtmf = 0; return; }
	if (code == KEY_UP) { ctl_sel = (ctl_sel + 3) % 4; return; }
	if (code == KEY_DOWN) { ctl_sel = (ctl_sel + 1) % 4; return; }
	if (code == KEY_ENTER) d = ctl_sel + 1;
	if (d == 1) { char o[40]; if (modem_raw(call_muted ? "AT+CMUT=0" : "AT+CMUT=1", o, sizeof o, 2000) == 0) call_muted = !call_muted; else say("mute: %.28s", modem_err()); }
	else if (d == 2) say("speaker: not in this build");
	else if (d == 3) { char o[40]; if (modem_raw(call_held ? "AT+CHLD=2" : "AT+CHLD=2", o, sizeof o, 3000) == 0) call_held = !call_held; else say("hold: %.28s", modem_err()); }
	else if (d == 4) call_dtmf = 1;
}

static void key_msgs(int code)
{
	if (code == KEY_UP && nconv) sel = (sel + nconv - 1) % nconv;
	else if (code == KEY_DOWN && nconv) sel = (sel + 1) % nconv;
	else if (code == KEY_BACKSPACE) goto_screen(S_NEWTO);
	else if (code == KEY_ENTER && nconv) { snprintf(chat_num, sizeof chat_num, "%s", convn[sel]); goto_screen(S_CHAT); }
	else if (code == KEY_SPACE) scr = S_HOME;
}

static void send_sms(void)
{
	if (!cbuf[0]) return;
	if (!ms.up) { say("modem not running"); return; }
	say("sending...");
	if (modem_sms_send(chat_num, cbuf) < 0) { say("send failed: %.20s", modem_err()); return; }
	cbuf[0] = 0;
	load_sms();
	chat_scroll = 0;
	say("sent");
}

static void key_chat(int code, int val)
{
	if (t9_key(&chat_t9, code, val)) return;
	if (val != 1) { if (val == 2 && code == KEY_BACKSPACE) cb_erase(NULL); return; }
	if (code == KEY_BACKSPACE) cb_erase(NULL);
	else if (code == KEY_ENTER) send_sms();
	else if (code == KEY_UP) chat_scroll++;
	else if (code == KEY_DOWN) { if (chat_scroll) chat_scroll--; }
	else if (code == KEY_SPACE || code == KEY_ESC) goto_screen(S_MSGS);
}
static void key_newto(int code, int val)
{
	if (val == 2 && code == KEY_0) { if (tobuf[0] && tobuf[strlen(tobuf) - 1] == '0') tobuf[strlen(tobuf) - 1] = '+'; return; }
	if (val != 1) return;
	int d = digit_of(code);
	if (d >= 0) to_put(NULL, (char)('0' + d));
	else if (code == KEY_BACKSPACE) to_erase(NULL);
	else if (code == KEY_ENTER && tobuf[0]) { snprintf(chat_num, sizeof chat_num, "%s", tobuf); goto_screen(S_CHAT); }
	else if (code == KEY_SPACE || code == KEY_ESC) goto_screen(S_MSGS);
}

static void key_data(int code)
{
	int d = digit_of(code);
	if (code == KEY_UP) { act_sel = (act_sel + 2) % 3; return; }
	if (code == KEY_DOWN) { act_sel = (act_sel + 1) % 3; return; }
	if (code == KEY_ENTER) d = act_sel + 1;
	if (d == 1) {
		if (!ms.up) { say("modem not running"); return; }
		/* the modem service does attach + PDP + mdm0 (os/linux/modem/phoned) */
		const char *ph = "/sdcard/.weaveros/mocord/phoned";
		if (access(ph, X_OK)) { say("phoned not installed"); return; }
		if (host_mode) { say("(host test: phoned data)"); return; }
		if (fork() == 0) { setsid(); execl("/bin/sh", "sh", ph, "data", ms.cgatt == 1 ? "off" : "on", (char *)NULL); _exit(127); }
		say(ms.cgatt == 1 ? "turning data off" : "connecting data...");
	} else if (d == 2 || d == 3) say("not in this build");
	else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
}

static void key_term(int code, int val)
{
	if (t9_key(&term_t9, code, val)) return;
	if (val == 2 && code == KEY_ESC) { scr = S_HOME; return; }
	if (val == 0) return;
	if (val == 2 && code != KEY_BACKSPACE && code < KEY_HOME) { if (code != KEY_UP && code != KEY_DOWN) return; }
	switch (code) {
	case KEY_ENTER: tsend("\r"); break;
	case KEY_BACKSPACE: tsend("\177"); break;
	case KEY_TAB: tsend("\t"); break;
	case KEY_ESC: if (val == 1) tsend("\003"); break;
	case KEY_UP: tsend("\033[A"); break;
	case KEY_DOWN: tsend("\033[B"); break;
	case KEY_RIGHT: tsend("\033[C"); break;
	case KEY_LEFT: tsend("\033[D"); break;
	case KEY_SPACE: if (val == 1) scr = S_HOME; break;
	}
}

static void key(int code, int val)
{
	if (locked) {
		if (val == 1) {
			if (code == KEY_BACKSPACE) unlock_arm = 1;
			else if (code == KEY_KPASTERISK && unlock_arm) { locked = 0; unlock_arm = 0; }
			else unlock_arm = 0;
		}
		return;
	}
	if (scr == S_DIAL) { key_dial(code, val); return; }
	if (scr == S_CALL) { key_call(code, val); return; }
	if (scr == S_CHAT) { key_chat(code, val); return; }
	if (scr == S_NEWTO) { key_newto(code, val); return; }
	if (scr == S_TERM) { key_term(code, val); return; }
	if (scr == S_APP) { apps_key(cur_app, code, val); return; }
	if (val != 1) return;
	switch (scr) {
	case S_HOME: key_home(code); return;
	case S_MSGS: key_msgs(code); return;
	case S_DATA: key_data(code); return;
	case S_CONTACTS:
		if (code == KEY_UP && ncon) sel = (sel + ncon - 1) % ncon;
		else if (code == KEY_DOWN && ncon) sel = (sel + 1) % ncon;
		else if ((code == KEY_BACKSPACE || code == KEY_ENTER || code == KEY_TAB) && ncon) { goto_screen(S_DIAL); snprintf(dialbuf, sizeof dialbuf, "%s", con[sel].num); }
		else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
		return;
	case S_SETTINGS:
		if (code == KEY_UP) sel = (sel + 2) % 3;
		else if (code == KEY_DOWN) sel = (sel + 1) % 3;
		else if (code == KEY_LEFT || code == KEY_RIGHT) {
			int dir = code == KEY_RIGHT ? 1 : -1;
			if (sel == 0) theme = (theme + 3 + dir) % 3;
			else if (sel == 1) { bright += dir * 10; bright = bright < 10 ? 10 : bright > 100 ? 100 : bright; apply_display(); }
			else { keylight = !keylight; apply_display(); }
		} else if (code == KEY_ENTER) { if (sel == 2) { keylight = !keylight; apply_display(); } save_prefs(); say("saved"); }
		else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
		set_palette(out_fd);
		return;
	case S_POWER: {
		int d = digit_of(code);
		if (code == KEY_UP || code == KEY_DOWN) { act_sel ^= 1; confirm = 0; return; }
		if (code == KEY_ENTER) d = act_sel + 1;
		if (d == 1 || d == 2) {
			if (confirm != d) { confirm = d; act_sel = d - 1; }
			else if (host_mode) say("(host test: not executed)");
			else { sync(); reboot(d == 1 ? RB_AUTOBOOT : RB_POWER_OFF); }
		} else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
		return;
	}
	default:
		if (code == KEY_SPACE || code == KEY_ESC || code == KEY_NUMERIC_POUND) scr = S_HOME;
	}
}

/* '#' goes home on screens that do not type with it */
static void key_top(int code, int val)
{
	if (apps_ringing() && val == 1) { locked = 0; scr = S_APP; cur_app = A_CLOCK; apps_key(A_CLOCK, code, 1); return; }
	if (!locked && val == 1 && code == KEY_NUMERIC_POUND && scr != S_DIAL && scr != S_CHAT && scr != S_NEWTO && scr != S_TERM && scr != S_CALL) { scr = S_HOME; return; }
	if (!locked && scr == S_HOME && val == 1 && code == KEY_ESC) return;
	if (!locked && val == 1 && code == KEY_ESC && scr != S_CALL && scr != S_TERM) { scr = S_HOME; return; }
	key(code, val);
}

/* ---- host key input -------------------------------------------------------------- */
static int stdin_key(char c, int *val)
{
	static const short k[10] = { KEY_0, KEY_1, KEY_2, KEY_3, KEY_4, KEY_5, KEY_6, KEY_7, KEY_8, KEY_9 };
	*val = 1;
	if (c >= '0' && c <= '9') return k[c - '0'];
	switch (c) {
	case '*': return KEY_KPASTERISK;
	case '#': return KEY_NUMERIC_POUND;
	case 'o': return KEY_ENTER;
	case 'u': return KEY_UP;
	case 'd': return KEY_DOWN;
	case 'l': return KEY_LEFT;
	case 'r': return KEY_RIGHT;
	case '[': return KEY_BACKSPACE;
	case ']': return KEY_SPACE;
	case 'g': return KEY_TAB;
	case 'e': return KEY_ESC;
	case 'E': *val = 2; return KEY_ESC;
	case 'Z': *val = 2; return KEY_0;
	}
	return -1;
}

static void on_term(int s) { (void)s; need_exit = 1; }
static void on_crash(int s) { fb_close(); signal(s, SIG_DFL); raise(s); }

int main(int argc, char **argv)
{
	const char *dev = "/dev/input/event0", *ttyname = NULL, *fbdev = "/dev/fb0", *fbout = NULL;
	int fake = 0, ifd = 0;

	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "--host")) host_mode = 1;
		else if (!strcmp(argv[i], "--fake")) fake = 1;
		else if (!strcmp(argv[i], "--input") && i + 1 < argc) dev = argv[++i];
		else if (!strcmp(argv[i], "--tty") && i + 1 < argc) ttyname = argv[++i];
		else if (!strcmp(argv[i], "--data") && i + 1 < argc) data_dir = argv[++i];
		else if (!strcmp(argv[i], "--fb") && i + 1 < argc) fbdev = argv[++i];
		else if (!strcmp(argv[i], "--fbout") && i + 1 < argc) fbout = argv[++i];
		else if (!strcmp(argv[i], "--text")) fbdev = NULL;
		else { fprintf(stderr, "usage: wtui [--host] [--fake] [--input DEV] [--tty DEV] [--data DIR] [--fb DEV | --fbout FILE | --text]\n"); return 2; }
	}
	if (fake) modem_use_fake();
	if (ttyname) {
		int t = open(ttyname, O_RDWR | O_NOCTTY);
		if (t < 0) { perror(ttyname); return 1; }
		out_fd = t;
	}
	signal(SIGPIPE, SIG_IGN);
	signal(SIGCHLD, SIG_DFL);
	signal(SIGTERM, on_term);
	signal(SIGINT, on_term);

	if (host_mode) {
		struct termios tio;
		if (tcgetattr(0, &tio) == 0) { cfmakeraw(&tio); tio.c_oflag |= OPOST | ONLCR; tcsetattr(0, TCSANOW, &tio); }
	} else {
		for (int i = 0; i < 50 && ifd <= 0; i++) { ifd = open(dev, O_RDONLY); if (ifd < 0) { ifd = 0; usleep(100000); } }
		if (ifd <= 0) { perror(dev); return 1; }
		if (ioctl(ifd, EVIOCGRAB, 1) < 0) perror("wtui: EVIOCGRAB");
		ifd_g = ifd;
		unsigned int rep[2] = { 600, 120 };
		ioctl(ifd, EVIOCSREP, rep);
	}
	/* the LCD: draw the cells ourselves (fb.c); else ANSI on the terminal */
	if (fbout) use_fb = fb_open_file(fbout, 240, 320) == 0;
	else if (fbdev && !host_mode) use_fb = fb_open(fbdev, ttyname) == 0;
	if (use_fb) { W = fb_cols(); H = fb_rows(); atexit(fb_close); signal(SIGSEGV, on_crash); signal(SIGABRT, on_crash); }
	else {
		struct winsize ws;
		if (ioctl(out_fd, TIOCGWINSZ, &ws) == 0 && ws.ws_col >= 20 && ws.ws_row >= 16) { W = ws.ws_col; H = ws.ws_row; }
		if (H > 32) H = 32;
		if (W > 40) W = 40;
	}
	if (W > 64) W = 64;	/* terminal line buffer width */
	grid_alloc();
	load_prefs();
	apply_display();
	load_contacts();
	dialt9 = (struct t9){ .last = -1, .mode = M_DIGIT, .put = dial_put, .erase = dial_erase };
	chat_t9 = (struct t9){ .last = -1, .put = cb_put, .erase = cb_erase };
	to_t9 = (struct t9){ .last = -1, .mode = M_DIGIT, .put = to_put, .erase = to_erase };
	term_t9 = (struct t9){ .last = -1, .shell = 1, .put = term_put, .erase = term_erase };
	if (!use_fb) { const char *s = "\033[?25l\033[?7l\033[2J"; if (write(out_fd, s, strlen(s)) < 0) { } }
	set_palette(out_fd);

	refresh_status();
	long last_status = now_ms(), last_conn = now_ms(), last_tick = 0;
	check_incoming();
	int was_up = ms.up;
	draw();
	/* test keys from the PC: echo 'ddo' > /tmp/wtui.keys (letters as in --host) */
	int kfd = -1;
	if (!host_mode) { mkfifo("/tmp/wtui.keys", 0600); kfd = open("/tmp/wtui.keys", O_RDWR | O_NONBLOCK); }
	while (!need_exit) {
		struct pollfd p[4];
		int np = 0, iin, imo = -1, ipt = -1, ikf = -1;
		iin = np; p[np++] = (struct pollfd){ .fd = host_mode ? 0 : ifd, .events = POLLIN };
		if (kfd >= 0) { ikf = np; p[np++] = (struct pollfd){ .fd = kfd, .events = POLLIN }; }
		if (modem_fd() >= 0) { imo = np; p[np++] = (struct pollfd){ .fd = modem_fd(), .events = POLLIN }; }
		if (pty >= 0) { ipt = np; p[np++] = (struct pollfd){ .fd = pty, .events = POLLIN }; }
		int r = poll(p, (nfds_t)np, 1000);
		int dirty = 0;
		if (r < 0 && errno != EINTR) break;
		if (r > 0) {
			if (p[iin].revents & (POLLIN | POLLHUP)) {
				if (host_mode) {
					char b[32];
					ssize_t n = read(0, b, sizeof b);
					if (n <= 0) break;
					for (ssize_t i = 0; i < n; i++) {
						if (b[i] == 'q') { need_exit = 1; break; }
						int v, c = stdin_key(b[i], &v);
						if (c >= 0) { if (v == 1) { key_top(c, 1); } else key_top(c, 2); }
					}
				} else {
					struct input_event ev[16];
					ssize_t n = read(ifd, ev, sizeof ev);
					if (n < 0 && errno != EINTR) { perror("wtui: read"); break; }
					for (size_t i = 0; n > 0 && i < (size_t)n / sizeof ev[0]; i++)
						if (ev[i].type == EV_KEY) key_top(ev[i].code, ev[i].value);
				}
				dirty = 1;
			}
			if (ikf >= 0 && (p[ikf].revents & POLLIN)) {
				char b[64];
				ssize_t n = read(kfd, b, sizeof b);
				for (ssize_t i = 0; i < n; i++) { int v, c = stdin_key(b[i], &v); if (c >= 0) key_top(c, v); }
				dirty = 1;
			}
			if (imo >= 0 && (p[imo].revents & (POLLIN | POLLHUP))) { if (modem_pump()) { refresh_status(); check_incoming(); if (in_call) call_tick(); } dirty = 1; }
			if (ipt >= 0 && (p[ipt].revents & (POLLIN | POLLHUP | POLLERR))) {
				char b[256];
				ssize_t n = read(pty, b, sizeof b);
				if (n > 0) tfeed(b, n);
				else { close(pty); pty = -1; tshell_dead = 1; waitpid(shell_pid, NULL, 0); tfeed("\r\n[shell exited]\r\n", 18); }
				dirty = 1;
			}
		}
		long t = now_ms();
		if (t - last_tick >= 1000) {	/* 1 s tick */
			last_tick = t;
			dirty = 1;
			int want = apps_tick();
			if (want >= 0 && !in_call) { locked = 0; scr = S_APP; cur_app = want; }
			if (scr == S_CALL && in_call) call_tick();
			else if (t - last_status >= 15000 && !locked) { last_status = t; refresh_status(); check_incoming(); }
		}
		if (!ms.up && t - last_conn >= 5000) { last_conn = t; refresh_status(); check_incoming(); }
		if (ms.up != was_up) { was_up = ms.up; dirty = 1; }
		if (dirty) draw();
	}
	if (use_fb) fb_close();
	else if (!host_mode || !fbout) { const char *s = "\033[?25h\033[?7h\033[0m\033[2J\033[H"; if (write(out_fd, s, strlen(s)) < 0) { } }
	return 0;
}
