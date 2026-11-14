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
#include "modem.h"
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

#define DATA_DIR "/sdcard/.weaveros"
#define TAP_MS 1000

/* ---- colours: palette indices of the console ---------------------------- */
enum { C_GROUND, C_DANGER, C_OK, C_ACCENT, C_LINE, C_AGENT, C_FROST, C_INK, C_DIM };
static const char *const accent_name[3] = { "Ember", "Forge", "Frost" };
static const char *const accent_hex[3] = { "ff8a2a", "ff9a3c", "4bc6e9" };
static const char *const pal_hex[9] = { "0b0714", "e5484d", "7bd88f", "ff8a2a", "3b2a3f", "b48cff", "4bc6e9", "e9def0", "a493b0" };
static int theme;

static void set_palette(int fd)
{
	char b[16 * 12], *p = b;
	for (int i = 0; i < 16; i++) {
		const char *h = i == C_ACCENT ? accent_hex[theme] : i < 9 ? pal_hex[i] : pal_hex[C_DIM];
		if (i == 9) h = pal_hex[C_DIM];
		p += sprintf(p, "\033]P%X%s", i, h);
	}
	if (write(fd, b, (size_t)(p - b)) < 0) { }
}

/* ---- screen grid ----------------------------------------------------------- */
static int W = 40, H = 26;
static uint8_t *bc, *ba, *fc, *fa;	/* back/front chars, attrs */
static int out_fd = 1;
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

static void txt(int x, int y, int fg, int bg, const char *fmt, ...)
{
	char s[128];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s, sizeof s, fmt, ap);
	va_end(ap);
	if (y < 0 || y >= H) return;
	for (int i = 0; s[i] && x + i < W; i++)
		if (x + i >= 0) { bc[y * W + x + i] = (uint8_t)s[i]; ba[y * W + x + i] = ATTR(fg, bg); }
}
static void rtxt(int y, int fg, int bg, const char *fmt, ...)	/* right aligned, 1 col margin */
{
	char s[128];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s, sizeof s, fmt, ap);
	va_end(ap);
	txt(W - 1 - (int)strlen(s), y, fg, bg, "%s", s);
}
static void fill(int y, int ch, int fg, int bg)
{
	if (y < 0 || y >= H) return;
	for (int x = 0; x < W; x++) { bc[y * W + x] = (uint8_t)ch; ba[y * W + x] = ATTR(fg, bg); }
}
static void title(const char *l, const char *r)
{
	fill(0, ' ', C_GROUND, C_ACCENT);
	txt(1, 0, C_GROUND, C_ACCENT, "%s", l);
	if (r) rtxt(0, C_GROUND, C_ACCENT, "%s", r);
}
static void rule(int y) { fill(y, '-', C_LINE, C_GROUND); }
static void footer(const char *l, const char *m, const char *r)
{
	rule(H - 2);
	txt(1, H - 1, C_ACCENT, C_GROUND, "%s", l);
	txt((W - (int)strlen(m)) / 2, H - 1, C_ACCENT, C_GROUND, "%s", m);
	rtxt(H - 1, C_ACCENT, C_GROUND, "%s", r);
}

static void flush(void)
{
	static char *ob; static size_t cap;
	size_t need = (size_t)W * H * 12 + 64;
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
					int f = ba[i] & 15, b = ba[i] >> 4;
					o += (size_t)sprintf(ob + o, "\033[%d;%dm", f < 8 ? 30 + f : 90 + f - 8, 40 + (b & 7));
					cur = ba[i];
				}
				ob[o++] = (char)bc[i];
				fc[i] = bc[i]; fa[i] = ba[i];
			}
		}
	}
	if (o && write(out_fd, ob, o) < 0) { }
}

/* ---- T9 (tables from t9keys.c) ---------------------------------------------- */
enum { M_LOWER, M_UPPER, M_DIGIT, M_COUNT };
static const char *const t9_text[10] = { " 0+", ".,?!-'@1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9" };
static const char *const t9_shell[10] = { "0+", ".,-/_:=~1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9" };
static const char t9_symbols[] = "*|>&;$\"'()<!?#%+@\\[]{}^`,";

struct t9 {
	int mode, last, idx, held, shell;
	long ms;
	void (*put)(void *, char);
	void (*erase)(void *);
	void *ctx;
};

static long now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}
static int digit_of(int code)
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
static int t9_key(struct t9 *t, int code, int val)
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
static const char *t9_label(const struct t9 *t) { return t->mode == M_LOWER ? "abc" : t->mode == M_UPPER ? "ABC" : "123"; }

/* ---- small data: contacts, prefs, battery, call log ------------------------- */
struct contact { char name[24], num[20]; };
#define MAXCON 120
static struct contact con[MAXCON];
static int ncon;
static const char *data_dir = DATA_DIR;

static char *path(const char *f) { static char b[160]; snprintf(b, sizeof b, "%s/%s", data_dir, f); return b; }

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
static void digits_only(const char *s, char *d, size_t n)
{
	size_t o = 0;
	for (; *s && o + 1 < n; s++) if ((*s >= '0' && *s <= '9') || *s == '+') d[o++] = *s;
	d[o] = 0;
}
static const char *name_of(const char *num)
{
	char a[24], b[24];
	digits_only(num, a, sizeof a);
	for (int i = 0; i < ncon; i++) {
		digits_only(con[i].num, b, sizeof b);
		if (!strcmp(a, b) && a[0]) return con[i].name;
	}
	return NULL;
}
static void load_prefs(void)
{
	FILE *f = fopen(path("prefs.txt"), "r");
	char l[80];
	if (!f) return;
	while (fgets(l, sizeof l, f))
		if (!strncmp(l, "theme=", 6))
			for (int i = 0; i < 3; i++) if (!strncmp(l + 6, accent_name[i], strlen(accent_name[i]))) theme = i;
	fclose(f);
}
static void save_prefs(void)
{
	/* keep other keys: rewrite only the theme line */
	char keep[512] = "", l[120];
	FILE *f = fopen(path("prefs.txt"), "r");
	if (f) { while (fgets(l, sizeof l, f)) if (strncmp(l, "theme=", 6) && strlen(keep) + strlen(l) < sizeof keep) strcat(keep, l); fclose(f); }
	f = fopen(path("prefs.txt"), "w");
	if (!f) return;
	fprintf(f, "%stheme=%s\n", keep, accent_name[theme]);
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
enum { S_HOME, S_DIAL, S_CALL, S_MSGS, S_NEWTO, S_CHAT, S_DATA, S_TERM, S_CONTACTS, S_SETTINGS, S_POWER, S_INFO };
static int scr = S_HOME;
static int host_mode, locked, unlock_arm;
static struct mstatus ms;
static int batt = -1;
static char batt_st[16];
static char note[40];			/* one-line message at the bottom */
static long note_until;
static char info_name[16];
static int need_exit;

static void say(const char *fmt, ...)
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

static void refresh_status(void)
{
	modem_status(&ms);
	batt = battery(batt_st, sizeof batt_st);
}
static void poll_calls(void)
{
	ncalls = ms.up ? modem_calls(calls, 3) : -1;
}

static int bars(void) { return ms.csq < 0 || ms.csq > 31 ? 0 : ms.csq == 0 ? 0 : ms.csq < 8 ? 1 : ms.csq < 14 ? 2 : ms.csq < 20 ? 3 : 4; }
static const char *act_name(int a) { return a == 0 || a == 1 ? "GSM" : a == 2 || a == 3 || a == 4 || a == 5 || a == 6 ? "3G" : a == 7 ? "LTE" : ""; }
static const char *reg_name(int r) { return r == 0 ? "not registered" : r == 1 ? "registered" : r == 2 ? "searching" : r == 3 ? "denied" : r == 5 ? "roaming" : "unknown"; }

static void sigbar(char *s)
{
	int b = bars();
	if (!ms.up) { strcpy(s, "no modem"); return; }
	snprintf(s, 16, "%s %.*s%.*s", act_name(ms.act), b, "||||", 4 - b, "....");
}

/* ---- calls ------------------------------------------------------------------- */
static void call_begin(const char *num, int incoming)
{
	snprintf(call_num, sizeof call_num, "%s", num);
	in_call = 1; call_seen = 0; call_dir_in = incoming; call_conn_known = 0;
	call_dial_ms = now_ms(); call_epoch = time(NULL);
	call_muted = call_held = call_dtmf = 0;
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

/* ---- screens: drawing ---------------------------------------------------------- */
static const char *const big[10][5] = {
	{ "###", "# #", "# #", "# #", "###" }, { " # ", "## ", " # ", " # ", "###" }, { "###", "  #", "###", "#  ", "###" },
	{ "###", "  #", "###", "  #", "###" }, { "# #", "# #", "###", "  #", "  #" }, { "###", "#  ", "###", "  #", "###" },
	{ "###", "#  ", "###", "# #", "###" }, { "###", "  #", "  #", "  #", "  #" }, { "###", "# #", "###", "# #", "###" },
	{ "###", "# #", "###", "  #", "###" },
};
static void bigtext(int y, int fg, const char *s)	/* digits and ':' */
{
	int w = 0;
	for (const char *p = s; *p; p++) w += (*p == ':' ? 1 : 3) + 1;
	int x = (W - w + 1) / 2;
	for (const char *p = s; *p; p++) {
		if (*p == ':') { txt(x, y + 1, fg, C_GROUND, "#"); txt(x, y + 3, fg, C_GROUND, "#"); x += 2; continue; }
		for (int r = 0; r < 5; r++) {
			const char *row = big[*p - '0'][r];
			for (int c = 0; c < 3; c++) if (row[c] == '#') txt(x + c, y + r, fg, C_GROUND, "#");
		}
		x += 4;
	}
}
static void status_title(const char *l)
{
	char sg[16], tm[8];
	time_t t = time(NULL);
	struct tm *lt = localtime(&t);
	strftime(tm, sizeof tm, "%H:%M", lt);
	sigbar(sg);
	char r[40];
	snprintf(r, sizeof r, "%s %s", sg, tm);
	title(l, r);
}
static void notice(void)
{
	if (note[0] && now_ms() < note_until) txt(1, H - 3, C_FROST, C_GROUND, "%.*s", W - 2, note);
	else note[0] = 0;
}
static void draw_info(const char *msg)
{
	status_title(info_name);
	txt(1, 3, C_INK, C_GROUND, "%s", msg);
	txt(1, 5, C_DIM, C_GROUND, "Not in this build.");
	footer("", "", "Back");
}

static void draw_home(void)
{
	char sg[16], tm[8], r[40], line[48], dt[40];
	time_t t = time(NULL);
	struct tm *lt = localtime(&t);
	strftime(tm, sizeof tm, "%H:%M", lt);
	sigbar(sg);
	fill(0, ' ', C_GROUND, C_ACCENT);
	snprintf(r, sizeof r, "%s %s", sg, tm);
	txt(1, 0, C_GROUND, C_ACCENT, "%.*s", W - 3 - (int)strlen(r), ms.up ? (ms.oper[0] ? ms.oper : "searching") : "WeaverOS");
	rtxt(0, C_GROUND, C_ACCENT, "%s", r);
	char bt[24];
	if (batt >= 0) snprintf(bt, sizeof bt, "BAT %d%%%s", batt, batt_st[0] == 'C' ? " chg" : "");
	else snprintf(bt, sizeof bt, "BAT n/a");
	snprintf(line, sizeof line, "%s  SIM %s  DATA %s", bt, ms.sim == 1 ? "ok" : ms.sim == 0 ? "no" : "--", ms.cgatt == 1 ? "on" : ms.cgatt == 0 ? "off" : "--");
	txt(1, 1, C_INK, C_GROUND, "%s", line);
	rule(2);
	bigtext(4, C_INK, tm);
	strftime(dt, sizeof dt, "%A %d %B", lt);
	txt((W - (int)strlen(dt)) / 2, 10, C_DIM, C_GROUND, "%s", dt);
	rule(12);
	static const char *const apps[10] = { "Power", "Call", "Messages", "Contacts", "Data", "Music", "Files", "Torch", "Settings", "Terminal" };
	static const int order[10] = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 0 };
	for (int i = 0; i < 10; i++) {
		int k = order[i];
		int x = (i % 2) ? W / 2 : 2, y = 13 + i / 2;
		txt(x, y, C_ACCENT, C_GROUND, "%d", k);
		txt(x + 2, y, C_INK, C_GROUND, "%s", apps[k]);
	}
	if (!ms.up) txt(1, 19, C_DANGER, C_GROUND, "modem not running");
	notice();
	footer("Menu", "", "Lock");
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
static void draw_dial(void)
{
	status_title("CALL");
	txt(1, 2, C_DIM, C_GROUND, "Number:");
	txt(1, 4, C_INK, C_GROUND, "> %s_", dialbuf);
	txt(1, 6, C_DIM, C_GROUND, "-- recent ----------------------------");
	for (int i = 0; i < nrecent; i++) {
		const char *nm = name_of(recent[i].num);
		char tm[16];
		time_t w = recent[i].when;
		strftime(tm, sizeof tm, "%d/%m %H:%M", localtime(&w));
		txt(1, 7 + i, i == dial_sel ? C_ACCENT : C_INK, C_GROUND, "%c %-12.12s %-3s %s", i == dial_sel ? '>' : ' ',
		    nm ? nm : recent[i].num, recent[i].dir == 'o' ? "out" : recent[i].dir == 'i' ? "in" : "mis", tm);
	}
	if (!nrecent) txt(3, 7, C_DIM, C_GROUND, "(no calls yet)");
	int idx[3], n;
	contact_matches(idx, &n, 3);
	txt(1, 12, C_DIM, C_GROUND, "-- contacts -------------------------");
	for (int i = 0; i < n; i++) txt(3, 13 + i, C_INK, C_GROUND, "%-12.12s %s", con[idx[i]].name, con[idx[i]].num);
	if (!n) txt(3, 13, C_DIM, C_GROUND, dialbuf[0] ? "(none)" : "(type digits)");
	if (!ms.up) txt(1, 17, C_DANGER, C_GROUND, "modem not running");
	notice();
	footer("Call", "Del", "Back");
}

static void draw_call(void)
{
	const char *nm = name_of(call_num);
	const char *st = !call_seen ? "dialling..." : cur.stat == 0 ? (call_held ? "on hold" : "connected") : cur.stat == 1 ? "held" : cur.stat == 2 ? "dialling..." : cur.stat == 3 ? "ringing..." : "incoming call";
	char r[40], sg[16];
	sigbar(sg);
	snprintf(r, sizeof r, "%s", sg);
	title(cur.stat >= 4 && call_seen ? "INCOMING" : "IN CALL", r);
	txt(1, 3, C_INK, C_GROUND, "%.*s", W - 2, nm ? nm : call_num[0] ? call_num : "unknown");
	if (nm) txt(1, 4, C_DIM, C_GROUND, "%s", call_num);
	if (call_conn_known) {
		long d = (now_ms() - call_conn_ms) / 1000;
		char t[24];
		snprintf(t, sizeof t, "%02ld:%02ld", d / 60, d % 60);
		bigtext(6, C_INK, t);
	}
	txt(1, 12, C_ACCENT, C_GROUND, "%s", st);
	rule(13);
	if (cur.stat >= 4 && call_seen) {
		txt(2, 14, C_ACCENT, C_GROUND, "Call/OK"); txt(10, 14, C_INK, C_GROUND, "Answer");
		txt(2, 15, C_ACCENT, C_GROUND, "Red"); txt(10, 15, C_INK, C_GROUND, "Reject");
	} else {
		txt(2, 14, C_ACCENT, C_GROUND, "1"); txt(4, 14, C_INK, C_GROUND, "Mute mic [%s]", call_muted ? "on" : "off");
		txt(2, 15, C_ACCENT, C_GROUND, "2"); txt(4, 15, C_DIM, C_GROUND, "Speaker (not in this build)");
		txt(2, 16, C_ACCENT, C_GROUND, "3"); txt(4, 16, C_INK, C_GROUND, "Hold [%s]", call_held ? "on" : "off");
		txt(2, 17, C_ACCENT, C_GROUND, "4"); txt(4, 17, C_INK, C_GROUND, "Keypad (DTMF) [%s]", call_dtmf ? "on" : "off");
		if (call_dtmf) txt(1, 18, C_DIM, C_GROUND, "press 0-9 * # to send tones");
	}
	notice();
	footer("", "End", "");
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
	if (nsm < 0) txt(1, 3, C_DANGER, C_GROUND, ms.up ? "cannot read messages" : "modem not running");
	else if (!nconv) txt(1, 3, C_DIM, C_GROUND, "(no messages)");
	for (int i = 0; i < nconv && 2 + i * 2 + 1 < H - 3; i++) {
		const char *nm = name_of(convn[i]);
		int last = -1, cnt = 0;
		for (int k = 0; k < nsm; k++) if (!strcmp(sm[k].num, convn[i])) { last = k; cnt++; }
		txt(1, 2 + i * 2, i == sel ? C_ACCENT : C_INK, C_GROUND, "%c %-20.20s %2d msg", i == sel ? '>' : ' ', nm ? nm : convn[i], cnt);
		if (last >= 0) txt(3, 3 + i * 2, C_DIM, C_GROUND, "%.*s", W - 4, sm[last].text);
	}
	notice();
	footer("New", "Open", "Back");
}
static void draw_newto(void)
{
	status_title("NEW MESSAGE");
	txt(1, 3, C_DIM, C_GROUND, "To (number):");
	txt(1, 5, C_INK, C_GROUND, "> %s_", tobuf);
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
	if (y < 2 || y >= H - 5) return 1;
	if (c->mine) txt(W - 1 - l, y, C_ACCENT, C_GROUND, "%.*s", l, s);
	else txt(1, y, C_INK, C_GROUND, "%.*s", l, s);
	return 1;
}
static void draw_chat(void)
{
	const char *nm = name_of(chat_num);
	status_title(nm ? nm : chat_num);
	int total = 0, w = W - 8;
	struct cl c = { 0, 0, 0, 0 };
	for (int i = 0; i < nsm; i++) if (!strcmp(sm[i].num, chat_num)) { c.n = 0; wrap_lines(sm[i].text, w, chat_count_emit, &c); total += c.n; }
	int vis = H - 7, first = total - vis - chat_scroll;
	if (first < 0) first = 0;
	c.n = 0; c.y0 = 2;
	/* n counts absolute line index; y = 2 + n - first */
	c.y1 = first;
	for (int i = 0; i < nsm; i++) if (!strcmp(sm[i].num, chat_num)) { c.mine = sm[i].mine; wrap_lines(sm[i].text, w, chat_draw_emit, &c); }
	if (!total) txt(1, 3, C_DIM, C_GROUND, "(no messages yet)");
	rule(H - 5);
	txt(1, H - 4, C_INK, C_GROUND, "> %.*s_", W - 4, strlen(cbuf) > (size_t)(W - 4) ? cbuf + strlen(cbuf) - (W - 4) : cbuf);
	txt(1, H - 3, C_DIM, C_GROUND, "%s T9  %d/160  ", t9_label(&chat_t9), (int)strlen(cbuf));
	if (note[0] && now_ms() < note_until) rtxt(H - 3, C_FROST, C_GROUND, "%s", note);
	footer("Del", "Send", "Back");
}

static const char *toggle_state(void) { return ms.cgatt == 1 ? "attached" : ms.cgatt == 0 ? "detached" : "unknown"; }
static void draw_data(void)
{
	status_title("DATA & NETWORK");
	if (!ms.up) { txt(1, 3, C_DANGER, C_GROUND, "modem not running"); txt(1, 4, C_DIM, C_GROUND, "(mocord is not listening on :4750)"); footer("", "", "Back"); return; }
	txt(1, 2, C_DIM, C_GROUND, "operator"); txt(12, 2, C_INK, C_GROUND, "%s", ms.oper[0] ? ms.oper : "-");
	txt(1, 3, C_DIM, C_GROUND, "radio"); txt(12, 3, C_INK, C_GROUND, "%s", ms.act >= 0 ? act_name(ms.act) : "-");
	txt(1, 4, C_DIM, C_GROUND, "signal");
	if (ms.csq >= 0 && ms.csq <= 31) txt(12, 4, C_INK, C_GROUND, "%d dBm %.*s%.*s", -113 + 2 * ms.csq, bars() * 2, "########", 8 - bars() * 2, "........");
	else txt(12, 4, C_INK, C_GROUND, "unknown");
	txt(1, 5, C_DIM, C_GROUND, "voice"); txt(12, 5, C_INK, C_GROUND, "%s", reg_name(ms.creg));
	txt(1, 6, C_DIM, C_GROUND, "packet"); txt(12, 6, C_INK, C_GROUND, "%s", reg_name(ms.cgreg));
	txt(1, 7, C_DIM, C_GROUND, "attach"); txt(12, 7, C_INK, C_GROUND, "%s", toggle_state());
	txt(1, 8, C_DIM, C_GROUND, "APN"); txt(12, 8, C_INK, C_GROUND, "%.*s", W - 13, ms.apn[0] ? ms.apn : "-");
	txt(1, 9, C_DIM, C_GROUND, "address"); txt(12, 9, C_DIM, C_GROUND, "not read");
	txt(1, 10, C_DIM, C_GROUND, "sent/recv"); txt(12, 10, C_DIM, C_GROUND, "not read");
	rule(12);
	txt(2, 13, C_ACCENT, C_GROUND, "1"); txt(4, 13, C_INK, C_GROUND, "Mobile data [%s]", ms.cgatt == 1 ? "on" : "off");
	txt(2, 14, C_ACCENT, C_GROUND, "2"); txt(4, 14, C_DIM, C_GROUND, "Edit APN (not in this build)");
	txt(2, 15, C_ACCENT, C_GROUND, "3"); txt(4, 15, C_DIM, C_GROUND, "Share to PC (not in this build)");
	notice();
	footer("Toggle", "", "Back");
}

static void draw_term(void)
{
	char tm[8];
	time_t t = time(NULL);
	strftime(tm, sizeof tm, "%H:%M", localtime(&t));
	char r[24];
	snprintf(r, sizeof r, "%s %s %s", tshell_dead ? "exited" : "sh", t9_label(&term_t9), tm);
	title("TERMINAL", r);
	int vis = H - 3, first = trow - (vis - 1);
	if (first < 0) first = 0;
	for (int i = 0; i < vis && first + i <= trow; i++) txt(0, 1 + i, C_INK, C_GROUND, "%.*s", W, tl[first + i]);
	int cy = 1 + trow - first;
	if (cy < H - 2 && tcol < W) { bc[cy * W + tcol] = bc[cy * W + tcol] ? bc[cy * W + tcol] : ' '; ba[cy * W + tcol] = ATTR(C_GROUND, C_INK); }
	rule(H - 2);
	txt(1, H - 1, C_ACCENT, C_GROUND, "Del");
	txt(6, H - 1, C_DIM, C_GROUND, "OK Enter  Call Tab");
	rtxt(H - 1, C_ACCENT, C_GROUND, "Home");
}

static void draw_contacts(void)
{
	status_title("CONTACTS");
	if (!ncon) { txt(1, 3, C_DIM, C_GROUND, "(no contacts)"); txt(1, 4, C_DIM, C_GROUND, "%.*s", W - 2, path("contacts.vcf")); }
	int vis = H - 5, first = sel >= vis ? sel - vis + 1 : 0;
	for (int i = 0; i < vis && first + i < ncon; i++) {
		int k = first + i;
		txt(1, 2 + i, k == sel ? C_ACCENT : C_INK, C_GROUND, "%c %-14.14s %s", k == sel ? '>' : ' ', con[k].name, con[k].num);
	}
	footer("Call", "", "Back");
}
static void draw_settings(void)
{
	status_title("SETTINGS");
	txt(1, 3, C_DIM, C_GROUND, "Accent colour (left/right):");
	for (int i = 0; i < 3; i++) txt(3, 5 + i, i == theme ? C_ACCENT : C_INK, C_GROUND, "%c %s", i == theme ? '>' : ' ', accent_name[i]);
	txt(1, 10, C_DIM, C_GROUND, "Saved to %.*s", W - 10, path("prefs.txt"));
	footer("", "OK Save", "Back");
}
static void draw_power(void)
{
	status_title("POWER");
	txt(2, 3, C_ACCENT, C_GROUND, "1"); txt(4, 3, C_INK, C_GROUND, "Reboot");
	txt(2, 4, C_ACCENT, C_GROUND, "2"); txt(4, 4, C_INK, C_GROUND, "Power off");
	txt(1, 7, C_DIM, C_GROUND, "Press the number twice to confirm.");
	notice();
	footer("", "", "Back");
}
static void draw_locked(void)
{
	char tm[8];
	time_t t = time(NULL);
	strftime(tm, sizeof tm, "%H:%M", localtime(&t));
	bigtext(8, C_INK, tm);
	txt((W - 12) / 2, 16, C_DIM, C_GROUND, "Locked");
	txt((W - 22) / 2, H - 2, C_DIM, C_GROUND, unlock_arm ? "now press *" : "left soft key, then *");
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
	default: draw_info(""); break;
	}
	flush();
}

/* ---- keys ---------------------------------------------------------------------- */
static int confirm;
static void goto_screen(int s)
{
	scr = s; sel = 0; confirm = 0;
	if (s == S_DIAL) { load_recent(); dial_sel = -1; dialbuf[0] = 0; dialt9.last = -1; }
	if (s == S_MSGS) { refresh_status(); load_sms(); }
	if (s == S_NEWTO) { tobuf[0] = 0; to_t9.last = -1; }
	if (s == S_CHAT) { cbuf[0] = 0; chat_scroll = 0; chat_t9.last = -1; }
	if (s == S_DATA) refresh_status();
	if (s == S_TERM) { shell_start(); }
	if (s == S_CONTACTS || s == S_DIAL) load_contacts();
}
static void open_info(const char *n) { snprintf(info_name, sizeof info_name, "%s", n); scr = S_INFO; }

static void do_dial(const char *num)
{
	if (!num[0]) return;
	if (!ms.up) { say("modem not running"); return; }
	if (modem_dial(num) < 0) { say("dial failed: %.24s", modem_err()); return; }
	call_begin(num, 0);
	call_tick();
}

static void key_home(int code)
{
	int d = digit_of(code);
	if (d >= 0) {
		switch (d) {
		case 1: goto_screen(S_DIAL); break;
		case 2: goto_screen(S_MSGS); break;
		case 3: goto_screen(S_CONTACTS); break;
		case 4: goto_screen(S_DATA); break;
		case 5: open_info("MUSIC"); break;
		case 6: open_info("FILES"); break;
		case 7: open_info("TORCH"); break;
		case 8: goto_screen(S_SETTINGS); break;
		case 9: goto_screen(S_TERM); break;
		case 0: goto_screen(S_POWER); break;
		}
		return;
	}
	if (code == KEY_TAB) goto_screen(S_DIAL);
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
	if (code == KEY_ESC || (!incoming && (code == KEY_ENTER)) || (incoming && code == KEY_ESC)) { modem_hangup(); call_tick(); if (in_call) call_end("call ended"); return; }
	if (incoming && (code == KEY_TAB || code == KEY_ENTER)) { if (modem_answer() < 0) say("answer failed"); call_tick(); return; }
	if (incoming) return;
	int d = digit_of(code);
	if (call_dtmf && (d >= 0 || code == KEY_KPASTERISK || code == KEY_NUMERIC_POUND)) {
		snprintf(c, sizeof c, "AT+VTS=%c", d >= 0 ? '0' + d : code == KEY_KPASTERISK ? '*' : '#');
		if (modem_raw(c, c, sizeof c, 2000) < 0) say("tone failed");
		if (d == 4 || code == KEY_BACKSPACE) call_dtmf = 0;
		return;
	}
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
	if (d == 1 || code == KEY_BACKSPACE) {
		char o[40];
		if (!ms.up) { say("modem not running"); return; }
		if (modem_raw(ms.cgatt == 1 ? "AT+CGATT=0" : "AT+CGATT=1", o, sizeof o, 20000) < 0) say("attach: %.28s", modem_err());
		refresh_status();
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
		if (code == KEY_LEFT) theme = (theme + 2) % 3;
		else if (code == KEY_RIGHT || code == KEY_DOWN) theme = (theme + 1) % 3;
		else if (code == KEY_UP) theme = (theme + 2) % 3;
		else if (code == KEY_ENTER) { save_prefs(); say("saved"); }
		else if (code == KEY_SPACE || code == KEY_ESC) scr = S_HOME;
		set_palette(out_fd);
		return;
	case S_POWER: {
		int d = digit_of(code);
		if (d == 1 || d == 2) {
			if (confirm != d) { confirm = d; say("press %d again to confirm", d); }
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

int main(int argc, char **argv)
{
	const char *dev = "/dev/input/event0", *ttyname = NULL;
	int fake = 0, ifd = 0;

	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "--host")) host_mode = 1;
		else if (!strcmp(argv[i], "--fake")) fake = 1;
		else if (!strcmp(argv[i], "--input") && i + 1 < argc) dev = argv[++i];
		else if (!strcmp(argv[i], "--tty") && i + 1 < argc) ttyname = argv[++i];
		else if (!strcmp(argv[i], "--data") && i + 1 < argc) data_dir = argv[++i];
		else { fprintf(stderr, "usage: wtui [--host] [--fake] [--input DEV] [--tty DEV] [--data DIR]\n"); return 2; }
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
		unsigned int rep[2] = { 600, 120 };
		ioctl(ifd, EVIOCSREP, rep);
	}
	struct winsize ws;
	if (ioctl(out_fd, TIOCGWINSZ, &ws) == 0 && ws.ws_col >= 20 && ws.ws_row >= 16) { W = ws.ws_col; H = ws.ws_row; }
	if (W > 64) W = 64;	/* terminal line buffer width */
	grid_alloc();
	load_prefs();
	load_contacts();
	dialt9 = (struct t9){ .last = -1, .mode = M_DIGIT, .put = dial_put, .erase = dial_erase };
	chat_t9 = (struct t9){ .last = -1, .put = cb_put, .erase = cb_erase };
	to_t9 = (struct t9){ .last = -1, .mode = M_DIGIT, .put = to_put, .erase = to_erase };
	term_t9 = (struct t9){ .last = -1, .shell = 1, .put = term_put, .erase = term_erase };
	{ const char *s = "\033[?25l\033[?7l\033[2J"; if (write(out_fd, s, strlen(s)) < 0) { } }
	set_palette(out_fd);

	refresh_status();
	long last_status = now_ms(), last_conn = now_ms(), last_tick = 0;
	check_incoming();
	int was_up = ms.up;
	draw();
	while (!need_exit) {
		struct pollfd p[3];
		int np = 0, iin, imo = -1, ipt = -1;
		iin = np; p[np++] = (struct pollfd){ .fd = host_mode ? 0 : ifd, .events = POLLIN };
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
			if (scr == S_CALL && in_call) call_tick();
			else if (t - last_status >= 15000 && !locked) { last_status = t; refresh_status(); check_incoming(); }
		}
		if (!ms.up && t - last_conn >= 5000) { last_conn = t; refresh_status(); check_incoming(); }
		if (ms.up != was_up) { was_up = ms.up; dirty = 1; }
		if (dirty) draw();
	}
	if (!host_mode) { const char *s = "\033[?25h\033[?7h\033[0m\033[2J\033[H"; if (write(out_fd, s, strlen(s)) < 0) { } }
	return 0;
}
