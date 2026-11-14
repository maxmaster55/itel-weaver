// SPDX-License-Identifier: GPL-2.0-only
/* apps.c: the wtui apps besides the phone ones: Apps (Weave .wapp apps, run
 * by the Rust shell in os/linux/gui: `weaveros --app ID`), Files, Torch,
 * Clock (stopwatch, timer, alarm) and the call log. */
#define _GNU_SOURCE
#include "ui.h"
#include "fb.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static int sysfs_write(const char *p, const char *v)
{
	int fd = open(p, O_WRONLY);
	if (fd < 0) return -1;
	ssize_t n = write(fd, v, strlen(v));
	close(fd);
	return n < 0 ? -1 : 0;
}
static int sysfs_int(const char *p)
{
	char b[16] = "";
	int fd = open(p, O_RDONLY);
	if (fd < 0) return -1;
	ssize_t n = read(fd, b, sizeof b - 1);
	close(fd);
	return n > 0 ? atoi(b) : -1;
}
#define LED_FLASH "/sys/class/leds/white:flash/brightness"
#define LED_VIB "/sys/class/leds/vibrator/brightness"

/* vibration in the background of the 1 s tick: on until vib_until */
static long vib_until;
static void vibrate(int ms)
{
	if (host_mode) return;
	sysfs_write(LED_VIB, ms > 0 ? "7" : "0");
	vib_until = ms > 0 ? now_ms() + ms : 0;
}

/* list scrolling helper: first visible row so sel stays in view */
static int first_row(int sel, int vis) { return sel >= vis ? sel - vis + 1 : 0; }

/* ---- Apps: Weave apps through the Rust shell ------------------------------ */
struct wapp { char id[32], name[32]; int builtin; };
static struct wapp wapps[40];
static int nwapps = -1, wsel;
static const char *weaveros_bin(void)
{
	const char *e = getenv("WEAVEROS");
	if (e && !access(e, X_OK)) return e;
	return "/bin/weaveros";
}
static void wapps_scan(void)
{
	char cmd[200], l[128];
	nwapps = 0;
	snprintf(cmd, sizeof cmd, "%s --list-apps --tty none 2>/dev/null", weaveros_bin());
	FILE *p = popen(cmd, "r");
	if (!p) return;
	while (nwapps < 40 && fgets(l, sizeof l, p)) {
		char *t1 = strchr(l, '\t'), *t2 = t1 ? strchr(t1 + 1, '\t') : NULL;
		if (!t2) continue;
		*t1 = *t2 = 0;
		snprintf(wapps[nwapps].id, sizeof wapps[0].id, "%s", l);
		snprintf(wapps[nwapps].name, sizeof wapps[0].name, "%s", t1 + 1);
		wapps[nwapps].builtin = !strncmp(t2 + 1, "builtin", 7);
		nwapps++;
	}
	pclose(p);
}
static void draw_wapps(void)
{
	status_title("APPS");
	frame("weave apps");
	if (nwapps <= 0) {
		txt(2, 3, C_DIM, C_GROUND, nwapps < 0 ? "looking..." : "no apps found");
		txt(2, 5, C_DIM, C_GROUND, "put .wapp files in /sdcard/apps");
		footer("", "", "Back");
		return;
	}
	int vis = (H - 6) / 2, f = first_row(wsel, vis);
	for (int i = 0; i < vis && f + i < nwapps; i++) {
		struct wapp *a = &wapps[f + i];
		int y = 3 + i * 2;
		item(2, y, W - 4, a->name, f + i == wsel, C_INK);
		txt(W - 11, y, C_DIM, -1, "%s", a->builtin ? "built in" : "card");
	}
	txt(2, H - 3, C_DIM, C_GROUND, "%d apps  /sdcard/apps", nwapps);
	footer("Reload", "Open", "Back");
}
static void key_wapps(int code)
{
	if (code == KEY_UP && nwapps > 0) wsel = (wsel + nwapps - 1) % nwapps;
	else if (code == KEY_DOWN && nwapps > 0) wsel = (wsel + 1) % nwapps;
	else if (code == KEY_BACKSPACE) wapps_scan();
	else if (code == KEY_ENTER && nwapps > 0) {
		char root[] = "/sdcard";
		char *argv[] = { (char *)weaveros_bin(), "--app", wapps[wsel].id, "--root", root,
				 "--prefs", path("prefs-gui.txt"), "--contacts", path("contacts.vcf"), NULL };
		if (run_external(argv) != 0) say("app stopped with an error");
	} else if (code == KEY_SPACE) go_home();
}

/* ---- Files ------------------------------------------------------------------ */
struct fent { char name[64]; int dir; long long size; time_t mt; };
static char cwd[256] = "/sdcard";
static struct fent *fl;
static int nfl, fsel, fconfirm;
static char *view;		/* text being viewed */
static int vlines, vtop;
static char vname[64];

static int fent_cmp(const void *a, const void *b)
{
	const struct fent *x = a, *y = b;
	if (x->dir != y->dir) return y->dir - x->dir;
	return strcasecmp(x->name, y->name);
}
static void files_scan(void)
{
	DIR *d = opendir(cwd);
	struct dirent *e;
	int cap = 0;
	nfl = 0; fconfirm = 0;
	if (!d) { say("%.30s", strerror(errno)); return; }
	while ((e = readdir(d))) {
		if (e->d_name[0] == '.' && (!e->d_name[1] || (e->d_name[1] == '.' && !e->d_name[2]))) continue;
		if (nfl == cap) { cap = cap ? cap * 2 : 64; fl = realloc(fl, (size_t)cap * sizeof *fl); }
		struct fent *f = &fl[nfl++];
		char p[400];
		struct stat st;
		snprintf(f->name, sizeof f->name, "%s", e->d_name);
		snprintf(p, sizeof p, "%s/%s", cwd, e->d_name);
		if (stat(p, &st)) memset(&st, 0, sizeof st);
		f->dir = S_ISDIR(st.st_mode); f->size = st.st_size; f->mt = st.st_mtime;
	}
	closedir(d);
	qsort(fl, (size_t)nfl, sizeof *fl, fent_cmp);
	if (fsel >= nfl) fsel = nfl ? nfl - 1 : 0;
}
static void human(long long n, char *b, size_t l)
{
	if (n < 1024) snprintf(b, l, "%lldB", n);
	else if (n < 1024 * 1024) snprintf(b, l, "%lldK", n / 1024);
	else snprintf(b, l, "%.1fM", (double)n / 1048576.0);
}
/* count/draw the wrapped lines of the viewed text */
static int view_lines(int draw, int top, int y0, int rows)
{
	int w = W - 3, n = 0;
	for (const char *p = view; *p;) {
		const char *e = strchr(p, '\n');
		int len = e ? (int)(e - p) : (int)strlen(p);
		do {
			int l = len > w ? w : len;
			if (draw && n >= top && n < top + rows) {
				char b[128];
				int k = 0;
				for (int i = 0; i < l && k < (int)sizeof b - 1; i++) b[k++] = p[i] == '\t' ? ' ' : (p[i] < 32 || (unsigned char)p[i] > 126) ? '.' : p[i];
				b[k] = 0;
				txt(2, y0 + n - top, C_INK, C_GROUND, "%s", b);
			}
			n++; p += l; len -= l;
		} while (len > 0);
		p = e ? e + 1 : p + len;
		if (!e) break;
	}
	return n;
}
static void open_file(const struct fent *f)
{
	char p[400];
	snprintf(p, sizeof p, "%s/%s", cwd, f->name);
	FILE *o = fopen(p, "rb");
	if (!o) { say("%.30s", strerror(errno)); return; }
	free(view);
	view = malloc(65537);
	size_t n = fread(view, 1, 65536, o);
	fclose(o);
	view[n] = 0;
	size_t bin = 0;
	for (size_t i = 0; i < n; i++) if (!view[i]) { view[i] = '.'; bin++; }
	if (bin > n / 8 && n > 64) { free(view); view = NULL; say("binary file: no viewer"); return; }
	snprintf(vname, sizeof vname, "%s", f->name);
	vtop = 0;
	vlines = view_lines(0, 0, 0, 0);
}
static void draw_files(void)
{
	status_title("FILES");
	if (view) {
		frame(vname);
		int rows = H - 5;
		view_lines(1, vtop, 2, rows);
		if (vlines > rows) {	/* scroll bar on the right border */
			int bh = rows * rows / vlines, by = vtop * (rows - bh) / (vlines - rows > 0 ? vlines - rows : 1);
			for (int i = 0; i < (bh < 1 ? 1 : bh); i++) put(W - 1, 2 + by + i, 0xDB, C_ACCENT, C_GROUND);
		}
		rtxt(H - 2, C_DIM, C_GROUND, " %d/%d ", vtop + 1, vlines);
		footer("", "", "Back");
		return;
	}
	char t[40];
	snprintf(t, sizeof t, "%.34s", strlen(cwd) > 34 ? cwd + strlen(cwd) - 34 : cwd);
	frame(t);
	if (!nfl) txt(2, 3, C_DIM, C_GROUND, "empty folder");
	int vis = H - 6, f = first_row(fsel, vis);
	for (int i = 0; i < vis && f + i < nfl; i++) {
		struct fent *e = &fl[f + i];
		int y = 2 + i, on = f + i == fsel;
		char sz[12];
		if (on) selbar(y);
		put(3, y, e->dir ? 0x10 : 0xFA, e->dir ? C_FROST : C_DIM, on ? C_SEL : C_GROUND);
		txt(5, y, on ? C_ACCENT : e->dir ? C_FROST : C_INK, -1, "%-24.24s", e->name);
		if (!e->dir) { human(e->size, sz, sizeof sz); txt(W - 2 - (int)strlen(sz), y, C_DIM, -1, "%s", sz); }
	}
	if (nfl) {
		struct fent *e = &fl[fsel];
		char tm[24];
		strftime(tm, sizeof tm, "%Y-%m-%d %H:%M", localtime(&e->mt));
		if (fconfirm) txt(2, H - 3, C_WARN, C_GROUND, "delete %.20s? Del again", e->name);
		else txt(2, H - 3, C_DIM, C_GROUND, "%d items  %s", nfl, e->mt ? tm : "");
	}
	notice();
	footer("Delete", "Open", "Back");
}
static void key_files(int code, int val)
{
	if (view) {
		int rows = H - 5, max = vlines > rows ? vlines - rows : 0;
		if (code == KEY_DOWN && vtop < max) vtop++;
		else if (code == KEY_UP && vtop > 0) vtop--;
		else if (code == KEY_RIGHT || code == KEY_ENTER) vtop = vtop + rows > max ? max : vtop + rows;
		else if (code == KEY_LEFT) vtop = vtop > rows ? vtop - rows : 0;
		else if (code == KEY_SPACE || code == KEY_BACKSPACE) { free(view); view = NULL; }
		return;
	}
	if (val != 1 && code != KEY_UP && code != KEY_DOWN) return;
	if (code != KEY_BACKSPACE) fconfirm = 0;
	if (code == KEY_UP && nfl) fsel = (fsel + nfl - 1) % nfl;
	else if (code == KEY_DOWN && nfl) fsel = (fsel + 1) % nfl;
	else if (code == KEY_LEFT && nfl) fsel = fsel > 10 ? fsel - 10 : 0;
	else if (code == KEY_RIGHT && nfl) fsel = fsel + 10 < nfl ? fsel + 10 : nfl - 1;
	else if (code == KEY_ENTER && nfl) {
		struct fent *e = &fl[fsel];
		if (e->dir) {
			size_t l = strlen(cwd);
			if (l + strlen(e->name) + 2 < sizeof cwd) { snprintf(cwd + l, sizeof cwd - l, "/%s", e->name); fsel = 0; files_scan(); }
		} else open_file(e);
	} else if (code == KEY_BACKSPACE && nfl) {
		if (!fconfirm) { fconfirm = 1; return; }
		char p[400];
		snprintf(p, sizeof p, "%s/%s", cwd, fl[fsel].name);
		if ((fl[fsel].dir ? rmdir(p) : unlink(p)) != 0) say("delete: %.24s", strerror(errno));
		else say("deleted");
		fconfirm = 0;
		files_scan();
	} else if (code == KEY_SPACE) {	/* Back: up one folder, home at the top */
		char *s = strrchr(cwd, '/');
		if (strcmp(cwd, "/sdcard") && s && s != cwd) {
			char was[64];
			snprintf(was, sizeof was, "%s", s + 1);
			*s = 0;
			files_scan();
			for (int i = 0; i < nfl; i++) if (!strcmp(fl[i].name, was)) fsel = i;
		} else go_home();
	}
}

/* ---- Torch -------------------------------------------------------------------- */
static void draw_torch(void)
{
	int on = sysfs_int(LED_FLASH) > 0;
	status_title("TORCH");
	frame("flash LED");
	/* a lamp made of blocks: head, then the beam when on */
	int cx = W / 2;
	for (int y = 0; y < 3; y++) for (int x = -4; x <= 4; x++) put(cx + x, 6 + y, y == 0 ? 0xDC : 0xDB, on ? C_WARN : C_LINE, C_GROUND);
	for (int y = 0; y < 6; y++) for (int x = -2; x <= 2; x++) put(cx + x, 9 + y, 0xDB, C_LINE, C_GROUND);
	if (on) for (int y = 1; y <= 4; y++) for (int x = -4 - y * 2; x <= 4 + y * 2; x++) put(cx + x, 6 - y, y % 2 ? 0xB1 : 0xB0, C_WARN, C_GROUND);
	txt(cx - 2, 17, on ? C_WARN : C_DIM, C_GROUND, "%s", on ? " ON " : "OFF");
	if (sysfs_int(LED_FLASH) < 0 && !host_mode) txt(2, 20, C_DANGER, C_GROUND, "no flash LED driver");
	footer("", on ? "Off" : "On", "Back");
}
static void key_torch(int code)
{
	if (code == KEY_ENTER || digit_of(code) == 0) {
		int on = sysfs_int(LED_FLASH) > 0;
		if (sysfs_write(LED_FLASH, on ? "0" : "1") < 0) say("torch: %.24s", strerror(errno));
	} else if (code == KEY_SPACE) go_home();
}

/* ---- Clock: stopwatch, timer, alarm ------------------------------------- */
static int ctab;		/* 0 stopwatch, 1 timer, 2 alarm */
static long sw_start, sw_acc; static int sw_run;
static long tm_end, tm_left; static int tm_run, tm_set = 5 * 60;
static char tm_digits[5];
static int al_on, al_h = 7, al_m = 0, ringing;
static long ring_since;
static char al_digits[5];
static void alarm_load(void)
{
	FILE *f = fopen(path("alarm.txt"), "r");
	if (f) { if (fscanf(f, "%d %d %d", &al_on, &al_h, &al_m) != 3) al_on = 0; fclose(f); }
}
static void alarm_save(void)
{
	FILE *f = fopen(path("alarm.txt"), "w");
	if (f) { fprintf(f, "%d %d %d\n", al_on, al_h, al_m); fclose(f); }
}
static void draw_clock(void)
{
	static const char *const tabs[3] = { "stopwatch", "timer", "alarm" };
	char b[16];
	status_title("CLOCK");
	frame("");
	int x = 2;
	for (int i = 0; i < 3; i++) {	/* tabs in the top border */
		if (i == ctab) txt(x, 1, C_BLACK, C_ACCENT, " %s ", tabs[i]);
		else txt(x, 1, C_DIM, C_GROUND, " %s ", tabs[i]);
		x += (int)strlen(tabs[i]) + 3;
	}
	if (ringing) {
		bigtext(6, (now_ms() / 500) % 2 ? C_WARN : C_DANGER, ringing == 1 ? "00:00" : "88:88");
		txt((W - 14) / 2, 13, C_WARN, C_GROUND, ringing == 1 ? "TIME IS UP" : "ALARM");
		footer("", "Stop", "");
		return;
	}
	if (ctab == 0) {
		long t = sw_acc + (sw_run ? now_ms() - sw_start : 0);
		snprintf(b, sizeof b, "%02ld:%02ld", t / 60000 % 100, t / 1000 % 60);
		bigtext(6, sw_run ? C_OK : C_ACCENT, b);
		txt(W / 2 - 1, 12, C_DIM, C_GROUND, ".%ld", t / 100 % 10);
		dotstate(2, 15, sw_run ? 1 : -1, sw_run ? "running" : t ? "paused" : "ready");
		footer("Reset", sw_run ? "Stop" : "Start", "Back");
	} else if (ctab == 1) {
		long left = tm_run ? (tm_end - now_ms() + 999) / 1000 : tm_left ? tm_left : tm_set;
		if (left < 0) left = 0;
		snprintf(b, sizeof b, "%02ld:%02ld", left / 60 % 100, left % 60);
		bigtext(6, tm_run ? C_OK : C_ACCENT, b);
		if (tm_digits[0]) txt(2, 15, C_INK, C_GROUND, "minutes: %s_", tm_digits);
		else dotstate(2, 15, tm_run ? 1 : -1, tm_run ? "running" : tm_left ? "paused" : "type minutes, OK starts");
		footer("Reset", tm_run ? "Pause" : "Start", "Back");
	} else {
		snprintf(b, sizeof b, "%02d:%02d", al_h, al_m);
		bigtext(6, al_on ? C_ACCENT : C_FAINT, b);
		if (al_digits[0]) txt(2, 15, C_INK, C_GROUND, "time: %s_", al_digits);
		else dotstate(2, 15, al_on, al_on ? "alarm on" : "alarm off");
		txt(2, 17, C_DIM, C_GROUND, "type HHMM to set, OK on/off");
		footer("", al_on ? "Turn off" : "Turn on", "Back");
	}
	txt(2, H - 3, C_DIM, C_GROUND, "%s %s switch", "\x11", "\x10");
}
static void key_clock(int code)
{
	int d = digit_of(code);
	if (ringing) { ringing = 0; vibrate(0); return; }
	if (code == KEY_LEFT) { ctab = (ctab + 2) % 3; return; }
	if (code == KEY_RIGHT) { ctab = (ctab + 1) % 3; return; }
	if (code == KEY_SPACE) { go_home(); return; }
	if (ctab == 0) {
		if (code == KEY_ENTER) { if (sw_run) sw_acc += now_ms() - sw_start; else sw_start = now_ms(); sw_run = !sw_run; }
		else if (code == KEY_BACKSPACE) { sw_run = 0; sw_acc = 0; }
	} else if (ctab == 1) {
		if (d >= 0 && !tm_run && strlen(tm_digits) < 3) { size_t l = strlen(tm_digits); tm_digits[l] = (char)('0' + d); tm_digits[l + 1] = 0; }
		else if (code == KEY_ENTER) {
			if (tm_digits[0]) { tm_set = atoi(tm_digits) * 60; tm_digits[0] = 0; tm_left = 0; if (!tm_set) return; }
			if (tm_run) { tm_left = (tm_end - now_ms() + 999) / 1000; tm_run = 0; }
			else { tm_end = now_ms() + (tm_left ? tm_left : tm_set) * 1000L; tm_run = 1; }
		} else if (code == KEY_BACKSPACE) { if (tm_digits[0]) tm_digits[strlen(tm_digits) - 1] = 0; else { tm_run = 0; tm_left = 0; } }
	} else {
		if (d >= 0 && strlen(al_digits) < 4) {
			size_t l = strlen(al_digits);
			al_digits[l] = (char)('0' + d); al_digits[l + 1] = 0;
			if (l == 3) {
				int v = atoi(al_digits), h = v / 100, m = v % 100;
				al_digits[0] = 0;
				if (h < 24 && m < 60) { al_h = h; al_m = m; al_on = 1; alarm_save(); say("alarm set %02d:%02d", h, m); }
				else say("not a time");
			}
		} else if (code == KEY_ENTER) { al_on = !al_on; alarm_save(); }
		else if (code == KEY_BACKSPACE && al_digits[0]) al_digits[strlen(al_digits) - 1] = 0;
	}
}

/* ---- call log -------------------------------------------------------------------- */
struct crec { char dir; char num[24]; long when, dur; };
static struct crec clog[60];
static int nclog, csel;
static void log_load(void)
{
	FILE *f = fopen(path("calls.txt"), "r");
	char l[120];
	struct crec r;
	nclog = 0;
	if (!f) return;
	while (fgets(l, sizeof l, f))
		if (sscanf(l, "%c %23s %ld %ld", &r.dir, r.num, &r.when, &r.dur) == 4) {
			if (nclog == 60) memmove(clog, clog + 1, 59 * sizeof *clog); else nclog++;
			clog[nclog - 1] = r;
		}
	fclose(f);
}
void dial_number(const char *num);
static void draw_log(void)
{
	status_title("CALL LOG");
	frame("recent calls");
	if (!nclog) txt(2, 3, C_DIM, C_GROUND, "no calls yet");
	int vis = (H - 5) / 2, f = first_row(csel, vis);
	for (int i = 0; i < vis && f + i < nclog; i++) {
		struct crec *r = &clog[nclog - 1 - (f + i)];
		const char *nm = name_of(r->num);
		int y = 2 + i * 2, on = f + i == csel;
		char tm[20];
		time_t w = r->when;
		strftime(tm, sizeof tm, "%d/%m %H:%M", localtime(&w));
		if (on) { selbar(y); selbar(y + 1); }
		txt(3, y, on ? C_ACCENT : C_INK, -1, "%-20.20s", nm ? nm : r->num);
		txt(W - 6, y, r->dir == 'm' ? C_DANGER : r->dir == 'i' ? C_OK : C_FROST, -1, "%s", r->dir == 'o' ? "out" : r->dir == 'i' ? "in" : "miss");
		txt(3, y + 1, C_DIM, -1, "%s  %ld:%02ld", tm, r->dur / 60, r->dur % 60);
	}
	footer("Call", "Call", "Back");
}
static void key_log(int code)
{
	if (code == KEY_UP && nclog) csel = (csel + nclog - 1) % nclog;
	else if (code == KEY_DOWN && nclog) csel = (csel + 1) % nclog;
	else if ((code == KEY_ENTER || code == KEY_TAB || code == KEY_BACKSPACE) && nclog) dial_number(clog[nclog - 1 - csel].num);
	else if (code == KEY_SPACE) go_home();
}

/* ---- dispatch ----------------------------------------------------------------- */
void apps_enter(int app)
{
	if (app == A_APPS) { nwapps = -1; wapps_scan(); }
	if (app == A_FILES && !view) files_scan();
	if (app == A_CLOCK) alarm_load();
	if (app == A_LOG) { log_load(); csel = 0; }
}
void apps_draw(int app)
{
	switch (app) {
	case A_APPS: draw_wapps(); break;
	case A_FILES: draw_files(); break;
	case A_TORCH: draw_torch(); break;
	case A_CLOCK: draw_clock(); break;
	case A_LOG: draw_log(); break;
	}
}
void apps_key(int app, int code, int val)
{
	if (app == A_FILES) { key_files(code, val); return; }
	if (val != 1) return;
	switch (app) {
	case A_APPS: key_wapps(code); break;
	case A_TORCH: key_torch(code); break;
	case A_CLOCK: key_clock(code); break;
	case A_LOG: key_log(code); break;
	}
}
/* every second: alarm and timer; returns A_CLOCK when the clock must show */
int apps_tick(void)
{
	static int loaded, last_min = -1;
	int want = -1;
	if (!loaded) { alarm_load(); loaded = 1; }
	if (vib_until && now_ms() > vib_until) vibrate(0);
	if (tm_run && now_ms() >= tm_end) { tm_run = 0; tm_left = 0; ringing = 1; ctab = 1; want = A_CLOCK; }
	time_t t = time(NULL);
	struct tm *lt = localtime(&t);
	if (al_on && lt->tm_hour == al_h && lt->tm_min == al_m && last_min != lt->tm_min && t > 1700000000) { ringing = 2; ctab = 2; want = A_CLOCK; }
	last_min = lt->tm_min;
	if (want >= 0) ring_since = now_ms();
	if (ringing && now_ms() - ring_since > 60000) { ringing = 0; vibrate(0); }
	if (ringing && lt->tm_sec % 2 == 0) vibrate(700);
	return want;
}
int apps_ringing(void) { return ringing; }
