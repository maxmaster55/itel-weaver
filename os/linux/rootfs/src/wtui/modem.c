#include "modem.h"
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

static char errbuf[48];
void modem_set_err(const char *e) { snprintf(errbuf, sizeof errbuf, "%s", e); }
const char *modem_err(void) { return errbuf; }

/* ---- real backend ------------------------------------------------------- */
static int sfd = -1;
static char rb[1024];
static size_t rl;
static int urc_seen;

static void rclose(void)
{
	if (sfd >= 0) close(sfd);
	sfd = -1;
	rl = 0;
}

static int ropen(void)
{
	if (sfd >= 0) return 1;
	struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(4750) };
	a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	int s = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	if (s < 0) return 0;
	if (connect(s, (struct sockaddr *)&a, sizeof a) < 0) { close(s); return 0; }	/* localhost: instant */
	sfd = s;
	rl = 0;
	return 1;
}

static int rfd(void) { return sfd; }

/* read what is available (waits up to ms); -1 = connection closed */
static int rfill(int ms)
{
	struct pollfd p = { .fd = sfd, .events = POLLIN };
	int r = poll(&p, 1, ms);
	if (r <= 0) return 0;
	if (rl >= sizeof rb - 1) rl = 0;	/* garbage without newline: drop */
	ssize_t n = read(sfd, rb + rl, sizeof rb - 1 - rl);
	if (n <= 0) { rclose(); modem_set_err("modem closed"); return -1; }
	rl += (size_t)n;
	return 1;
}

/* pop one line (without CR/LF); a bare "> " prompt counts as a line */
static int rline(char *l, size_t n)
{
	char *nl = memchr(rb, '\n', rl);
	size_t len;
	if (nl) len = (size_t)(nl - rb) + 1;
	else if (rl >= 2 && rb[0] == '>' && rb[1] == ' ') len = 2;
	else return 0;
	size_t c = len;
	while (c && (rb[c - 1] == '\n' || rb[c - 1] == '\r')) c--;
	if (c >= n) c = n - 1;
	memcpy(l, rb, c);
	l[c] = 0;
	memmove(rb, rb + len, rl - len);
	rl -= len;
	return 1;
}

static int is_urc(const char *l, int in_cmd)
{
	if (!strncmp(l, "RING", 4) || !strncmp(l, "NO CARRIER", 10) || !strncmp(l, "^DSCI", 5) ||
	    !strncmp(l, "+CRING", 6) || !strncmp(l, "+CMTI", 5) || !strncmp(l, "BUSY", 4))
		return 1;
	if (!in_cmd && (!strncmp(l, "+CREG", 5) || !strncmp(l, "+CGREG", 6) || !strncmp(l, "+CLCC", 5)))
		return 1;
	return 0;
}

static int rpump(void)
{
	char l[200];
	int ev = 0;
	if (sfd < 0) return 0;
	for (;;) {
		while (rline(l, sizeof l))
			if (is_urc(l, 0)) ev = 1;
		if (rfill(0) <= 0) break;
	}
	if (sfd < 0) ev = 1;
	if (urc_seen) { ev = 1; urc_seen = 0; }
	return ev;
}

static long now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

/* collect response lines until a final result; stops at a "> " prompt if want_prompt */
static int rwait(char *out, size_t n, int ms, const char *cmd, int want_prompt)
{
	char l[200];
	long end = now_ms() + ms;
	size_t o = 0;
	if (out && n) out[0] = 0;
	for (;;) {
		while (rline(l, sizeof l)) {
			if (!l[0] || (cmd && !strcmp(l, cmd))) continue;
			if (is_urc(l, 1)) urc_seen = 1;
			if (want_prompt && !strcmp(l, "> ")) return 0;
			if (!strcmp(l, "OK")) return 0;
			if (!strcmp(l, "ERROR") || !strncmp(l, "+CME ERROR", 10) || !strncmp(l, "+CMS ERROR", 10)) {
				modem_set_err(l);
				return -1;
			}
			if (out && o + strlen(l) + 2 < n) o += (size_t)snprintf(out + o, n - o, "%s\n", l);
		}
		long left = end - now_ms();
		if (left <= 0) { modem_set_err("timeout"); return -1; }
		if (rfill((int)left) < 0) return -1;
	}
}

static int rcmd(const char *cmd, char *out, size_t n, int ms)
{
	if (sfd < 0) { modem_set_err("modem not running"); return -1; }
	rpump();
	if (sfd < 0) { modem_set_err("modem not running"); return -1; }
	char b[200];
	int len = snprintf(b, sizeof b, "%s\n", cmd);
	if (write(sfd, b, (size_t)len) != len) { rclose(); modem_set_err("modem closed"); return -1; }
	return rwait(out, n, ms, cmd, 0);
}

static int rsms(const char *num, const char *text)
{
	char b[260], o[120];
	if (sfd < 0) { modem_set_err("modem not running"); return -1; }
	rpump();
	int len = snprintf(b, sizeof b, "AT+CMGS=\"%s\"\n", num);
	if (write(sfd, b, (size_t)len) != len) { rclose(); return -1; }
	if (rwait(o, sizeof o, 3000, b, 1) < 0) return -1;
	len = snprintf(b, sizeof b, "%s%c", text, 0x1a);
	if (write(sfd, b, (size_t)len) != len) { rclose(); return -1; }
	return rwait(o, sizeof o, 30000, NULL, 0);
}

static const struct modem_ops real_ops = { ropen, rfd, rpump, rcmd, rsms };
static const struct modem_ops *ops = &real_ops;

void modem_use_fake(void) { ops = &fake_ops; }
int modem_connect(void) { return ops->open(); }
int modem_up(void) { return ops->open(); }
int modem_fd(void) { return ops->fd(); }
int modem_pump(void) { return ops->pump(); }
int modem_raw(const char *c, char *o, size_t n, int ms) { return ops->cmd(c, o, n, ms); }

/* ---- parsing helpers ------------------------------------------------------ */
static const char *find(const char *buf, const char *prefix)
{
	size_t pl = strlen(prefix);
	for (const char *p = buf; p && *p;) {
		if (!strncmp(p, prefix, pl)) return p + pl;
		p = strchr(p, '\n');
		if (p) p++;
	}
	return NULL;
}

static void quoted(const char *p, char *dst, size_t n)
{
	dst[0] = 0;
	const char *a = strchr(p, '"');
	if (!a) return;
	const char *b = strchr(++a, '"');
	if (!b) return;
	size_t l = (size_t)(b - a);
	if (l >= n) l = n - 1;
	memcpy(dst, a, l);
	dst[l] = 0;
}

int modem_status(struct mstatus *s)
{
	char o[200];
	const char *p;
	memset(s, 0, sizeof *s);
	s->csq = s->act = s->creg = s->cgreg = s->cgatt = s->sim = -1;
	s->up = ops->open();
	if (!s->up) return -1;
	if (ops->cmd("AT+CSQ", o, sizeof o, 2000) == 0 && (p = find(o, "+CSQ:"))) s->csq = atoi(p);
	if (ops->cmd("AT+COPS?", o, sizeof o, 2000) == 0 && (p = find(o, "+COPS:"))) {
		quoted(p, s->oper, sizeof s->oper);
		const char *q = strrchr(p, ',');
		if (q && strchr(p, '"') && q > strrchr(p, '"')) s->act = atoi(q + 1);
	}
	/* numeric operator ("60202"): ask for names from now on (+COPS=3,0) */
	if (s->oper[0] >= '0' && s->oper[0] <= '9' && ops->cmd("AT+COPS=3,0", o, sizeof o, 2000) == 0 &&
	    ops->cmd("AT+COPS?", o, sizeof o, 2000) == 0 && (p = find(o, "+COPS:")))
		quoted(p, s->oper, sizeof s->oper);
	if (ops->cmd("AT+CREG?", o, sizeof o, 2000) == 0 && (p = find(o, "+CREG:")) && (p = strchr(p, ','))) s->creg = atoi(p + 1);
	if (ops->cmd("AT+CGREG?", o, sizeof o, 2000) == 0 && (p = find(o, "+CGREG:")) && (p = strchr(p, ','))) s->cgreg = atoi(p + 1);
	if (ops->cmd("AT+CGATT?", o, sizeof o, 2000) == 0 && (p = find(o, "+CGATT:"))) s->cgatt = atoi(p);
	if (ops->cmd("AT+CPIN?", o, sizeof o, 2000) == 0 && (p = find(o, "+CPIN:"))) s->sim = strstr(p, "READY") == p + (*p == ' ');
	if (ops->cmd("AT+CGDCONT?", o, sizeof o, 2000) == 0 && (p = find(o, "+CGDCONT:"))) {
		const char *q = strchr(p, '"');	/* type */
		if (q && (q = strchr(q + 1, '"')) && (q = strchr(q + 1, '"'))) {
			const char *e = strchr(q + 1, '"');
			if (e) { size_t l = (size_t)(e - q - 1); if (l >= sizeof s->apn) l = sizeof s->apn - 1; memcpy(s->apn, q + 1, l); s->apn[l] = 0; }
		}
	}
	return 0;
}

int modem_calls(struct mcall *c, int max)
{
	char o[400];
	int n = 0;
	if (ops->cmd("AT+CLCC", o, sizeof o, 2000) < 0) return -1;
	for (const char *p = o; p && *p && n < max;) {
		if (!strncmp(p, "+CLCC:", 6)) {
			int idx, dir, stat, mode, mpty;
			if (sscanf(p + 6, " %d,%d,%d,%d,%d", &idx, &dir, &stat, &mode, &mpty) >= 3) {
				c[n].idx = idx; c[n].dir = dir; c[n].stat = stat;
				quoted(p, c[n].num, sizeof c[n].num);
				n++;
			}
		}
		p = strchr(p, '\n');
		if (p) p++;
	}
	return n;
}

static int simple(const char *c) { char o[80]; return ops->cmd(c, o, sizeof o, 5000); }
int modem_dial(const char *num)
{
	char c[48], o[80];
	snprintf(c, sizeof c, "ATD%s;", num);
	return ops->cmd(c, o, sizeof o, 15000);
}
int modem_answer(void) { return simple("ATA"); }
int modem_hangup(void) { return simple("ATH"); }

int modem_sms_list(struct msms *m, int max)
{
	static char o[8192];	/* shared, text mode CMGL output */
	int n = 0;
	if (ops->cmd("AT+CMGF=1", o, sizeof o, 2000) < 0) return -1;
	if (ops->cmd("AT+CMGL=\"ALL\"", o, sizeof o, 10000) < 0) return -1;
	for (char *p = o; p && *p && n < max;) {
		char *e = strchr(p, '\n');
		if (e) *e = 0;
		if (!strncmp(p, "+CMGL:", 6)) {
			struct msms *s = &m[n];
			memset(s, 0, sizeof *s);
			s->idx = atoi(p + 6);
			char *q = strchr(p, '"');		/* status */
			if (q) s->mine = !strncmp(q + 1, "STO", 3);
			/* fields in order: "stat","num",,"date" */
			char *f[8]; int nf = 0;
			for (char *c = p; *c && nf < 8; c++)
				if (*c == '"') { f[nf++] = c + 1; char *z = strchr(c + 1, '"'); if (!z) break; *z = 0; c = z; }
			if (nf > 1) snprintf(s->num, sizeof s->num, "%s", f[1]);
			if (nf > 2) snprintf(s->date, sizeof s->date, "%s", f[2]);
			if (e) { p = e + 1; char *e2 = strchr(p, '\n'); if (e2) *e2 = 0;
				snprintf(s->text, sizeof s->text, "%s", p);
				size_t l = strlen(s->text); while (l && s->text[l - 1] == '\r') s->text[--l] = 0;
				n++; e = e2; }
		}
		p = e ? e + 1 : NULL;
	}
	return n;
}

int modem_sms_send(const char *num, const char *text)
{
	char o[80];
	if (ops->cmd("AT+CMGF=1", o, sizeof o, 2000) < 0) return -1;
	return ops->sms_send(num, text);
}

/* ---- fake backend --------------------------------------------------------- */
static int f_call;	/* 0 none 1 dialling 2 active 3 incoming */
static int f_polls;
static char f_num[24];
static int f_att;
static int f_init;
static struct { int mine; char num[24], date[24], text[100]; } f_sms[16] = {
	{ 0, "+201001234567", "26/11/14,13:58:02+08", "Are you coming tonight?" },
	{ 1, "+201001234567", "26/11/14,14:01:10+08", "Yes, around eight." },
	{ 0, "+201001234567", "26/11/14,14:02:44+08", "Great, see you then" },
	{ 0, "+20225551234", "26/11/13,09:12:00+08", "Your parcel arrives Sunday" },
};
static int f_nsms = 4;

static int fopen_(void)
{
	if (!f_init) { f_init = 1; if (getenv("WTUI_FAKE_RING")) { f_call = 3; strcpy(f_num, "+201001234567"); } if (getenv("WTUI_FAKE_ATT")) f_att = 1; }
	return getenv("WTUI_FAKE_DOWN") ? 0 : 1;
}
static int ffd(void) { return -1; }
static int fpump(void) { return 0; }
static int fcmd(const char *c, char *o, size_t n, int ms)
{
	(void)ms;
	if (!fopen_()) { modem_set_err("modem not running"); return -1; }
	o[0] = 0;
	if (!strcmp(c, "AT+CSQ")) snprintf(o, n, "+CSQ: 24,5\n");
	else if (!strcmp(c, "AT+COPS?")) snprintf(o, n, "+COPS: 0,0,\"Vodafone EG\",0\n");
	else if (!strcmp(c, "AT+CREG?")) snprintf(o, n, "+CREG: 0,1\n");
	else if (!strcmp(c, "AT+CGREG?")) snprintf(o, n, "+CGREG: 0,%d\n", f_att ? 1 : 0);
	else if (!strcmp(c, "AT+CGATT?")) snprintf(o, n, "+CGATT: %d\n", f_att);
	else if (!strcmp(c, "AT+CPIN?")) snprintf(o, n, "+CPIN: READY\n");
	else if (!strcmp(c, "AT+CGDCONT?")) snprintf(o, n, "+CGDCONT: 1,\"IP\",\"internet.vodafone.net\",\"0.0.0.0\",0,0\n");
	else if (!strncmp(c, "AT+CGATT=", 9)) f_att = c[9] == '1';
	else if (!strcmp(c, "AT+CLCC")) {
		if (f_call == 1 && ++f_polls > 2) f_call = 2;
		if (f_call == 1) snprintf(o, n, "+CLCC: 1,0,3,0,0,\"%s\",129\n", f_num);
		else if (f_call == 2) snprintf(o, n, "+CLCC: 1,0,0,0,0,\"%s\",129\n", f_num);
		else if (f_call == 3) snprintf(o, n, "+CLCC: 1,1,4,0,0,\"%s\",129\n", f_num);
	} else if (!strncmp(c, "ATD", 3)) { snprintf(f_num, sizeof f_num, "%.*s", (int)strcspn(c + 3, ";"), c + 3); f_call = 1; f_polls = 0; }
	else if (!strcmp(c, "ATA")) f_call = 2;
	else if (!strcmp(c, "ATH")) f_call = 0;
	else if (!strcmp(c, "AT+CMGL=\"ALL\"")) {
		size_t k = 0;
		for (int i = 0; i < f_nsms && k < n; i++)
			k += (size_t)snprintf(o + k, n - k, "+CMGL: %d,\"%s\",\"%s\",,\"%s\"\n%s\n", i + 1,
					      f_sms[i].mine ? "STO SENT" : "REC READ", f_sms[i].num, f_sms[i].date, f_sms[i].text);
	} else if (strncmp(c, "AT+CMGF", 7) && strncmp(c, "AT+CMUT", 7) && strncmp(c, "AT+CHLD", 7) && strncmp(c, "AT+VTS", 6)) {
		modem_set_err("ERROR");
		return -1;
	}
	return 0;
}
static int fsms(const char *num, const char *text)
{
	if (!fopen_()) { modem_set_err("modem not running"); return -1; }
	if (f_nsms < 16) {
		f_sms[f_nsms].mine = 1;
		snprintf(f_sms[f_nsms].num, 24, "%s", num);
		snprintf(f_sms[f_nsms].date, 24, "26/11/14,14:40:00+08");
		snprintf(f_sms[f_nsms].text, 100, "%s", text);
		f_nsms++;
	}
	return 0;
}
const struct modem_ops fake_ops = { fopen_, ffd, fpump, fcmd, fsms };
