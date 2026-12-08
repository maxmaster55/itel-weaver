// SPDX-License-Identifier: GPL-2.0-only
/*
 * wcnd: Wi-Fi on the Marlin2 chip, in user space (docs/connectivity.md).
 *
 * Owns /dev/wcn while it runs. Speaks the chip's Wi-Fi protocol (Unisoc
 * sprdwl as in the phone's stock UserImg, docs/connectivity.md section 8 and docs/connectivity.md),
 * gives Linux a network interface "wlan0" through a TAP device, does the
 * WPA2-PSK 4-way handshake itself (stock ran wpa_supplicant for that), and
 * runs busybox udhcpc. Controlled over /run/wcnd.sock, one line per
 * connection; the same binary is the client:
 *
 *   wcnd daemon            start (forks; log /tmp/wcnd.log)
 *   wcnd status            state, ssid, bssid, channel, rssi, ip
 *   wcnd scan              scan and print "bss BSSID CH RSSI SEC SSIDHEX"
 *   wcnd results           the last scan
 *   wcnd connect SSID [PASSPHRASE]   (saved for auto connect)
 *   wcnd disconnect | forget SSID | saved | down
 *   wcnd wcnctl fm ...     (wcnctl forwards fm/bt here while wcnd runs)
 *
 * udhcpc calls this binary back as its script (argv[1] = bound, renew,
 * deconfig, leasefail): address, default route (Wi-Fi before mobile data)
 * and /etc/resolv.conf.
 */
#define WCN_LIB
#pragma GCC diagnostic ignored "-Wunused-function"
#include "wcnctl.c"
#include "wcn-crypto.h"

#include <arpa/inet.h>
#include <ctype.h>
#include <stdarg.h>
#include <linux/if.h>
#include <linux/if_tun.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>

#define SOCK_PATH	"/run/wcnd.sock"
#define LOG_PATH	"/tmp/wcnd.log"
#define LOG_MAX		(256 * 1024)
#define DIR_PATH	"/sdcard/.weaveros/wcn"
#define NETS_PATH	DIR_PATH "/networks"	/* "SSIDHEX PMKHEX|open" per line */
#define MAC_PATH	DIR_PATH "/mac"
#define STATE_PATH	"/run/wcnd.state"	/* the status text, for readers without the socket */
#define IFNAME		"wlan0"

/* sprdwl (stock 0x885dfb28 names, 0x885e0170 header) */
#define CMD_GET_INFO	1
#define CMD_OPEN	3
#define CMD_CLOSE	4
#define CMD_CONNECT	10
#define CMD_SCAN	11
#define CMD_DISCONNECT	13
#define CMD_KEY		14
#define CMD_GET_STATION	16
#define CMD_SET_IE	25
#define CMD_NOTIFY_IP	26
#define EVT_CONNECT	0x80
#define EVT_DISCONNECT	0x81
#define EVT_SCAN_DONE	0x82
#define EVT_MGMT_FRAME	0x83
#define EVT_FLOWCON	0xb3
#define MODE_STA	1

enum st { S_OFF, S_IDLE, S_SCANNING, S_CONNECTING, S_HANDSHAKE, S_DHCP, S_CONNECTED };
static const char *st_name[] = { "off", "idle", "scanning", "connecting", "handshake", "dhcp", "connected" };

struct bss {
	uint8_t bssid[6], ssid[32], slen, ch;
	int8_t rssi;
	uint8_t sec;		/* 0 open, 1 wpa2-psk, 2 wpa (tkip only), 3 wep, 4 sae / other */
	uint8_t gcipher;	/* group cipher suite type: 2 TKIP, 4 CCMP */
	long seen;
};
static const char *sec_name[] = { "open", "wpa2", "wpa", "wep", "other" };

static struct {
	enum st st;
	uint8_t mac[6];
	int tap, lsock;
	struct bss bss[48];
	int nbss, scan_done;
	long scan_end, next_auto, next_sta, next_route, act_until;
	/* the network we join */
	struct bss cur;
	uint8_t pmk[32];
	int psk;
	long deadline;
	char err[80];
	/* 4-way handshake */
	uint8_t anonce[32], snonce[32], ptk[48], replay[8], ie[24];
	int ie_len, ptk_ok;
	/* data credits (event 0xb3, data frames with bit 4) */
	int cred[3], cred_seen;
	/* dhcp */
	pid_t dhcp;
	char ip[20], gw[20];
	long txp, rxp;
	/* command answer */
	int want_id, got;
	uint8_t ans[128];
	size_t alen;
	int8_t astatus;
	/* async PBKDF2 child (avoids blocking /dev/wcn & control socket) */
	pid_t pmk_pid;
	int pmk_fd;
	struct bss pmk_bss;
	uint8_t pmk_buf[32];
	size_t pmk_got;
	int fm_on;		/* FM radio active via forwarded wcnctl */
} W;

static int is_daemon;
static volatile sig_atomic_t stop_req;

static void on_stop(int sig)
{
	stop_req = sig;
}

static void log_bound(void)
{
	struct stat st;

	if (!is_daemon)
		return;
	if (fstat(1, &st) == 0 && S_ISREG(st.st_mode) && st.st_size >= LOG_MAX) {
		fflush(stdout);
		fflush(stderr);
		rename(LOG_PATH, LOG_PATH ".1");
		if (freopen(LOG_PATH, "a", stdout)) {
			dup2(1, 2);
		} else if (ftruncate(1, 0) == 0) {
			lseek(1, 0, SEEK_SET);
		}
	}
}

static void logf_(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
static void logf_(const char *fmt, ...)
{
	va_list ap;
	struct timespec t;

	log_bound();
	clock_gettime(CLOCK_MONOTONIC, &t);
	printf("[%5ld.%03ld] ", (long)t.tv_sec, t.tv_nsec / 1000000);
	va_start(ap, fmt);
	vprintf(fmt, ap);
	va_end(ap);
	putchar('\n');
	fflush(stdout);
}
#define L(...) logf_(__VA_ARGS__)

static void hex(char *out, const uint8_t *p, size_t n)
{
	size_t i;

	for (i = 0; i < n; i++)
		sprintf(out + 2 * i, "%02x", p[i]);
	out[2 * n] = 0;
}

static int unhexs(const char *s, uint8_t *out, size_t max)
{
	size_t n = 0;

	while (s[0] && s[1] && n < max) {
		unsigned v;

		if (!isxdigit((unsigned char)s[0]) || !isxdigit((unsigned char)s[1]) || sscanf(s, "%2x", &v) != 1)
			return -1;
		out[n++] = v;
		s += 2;
	}
	return *s && n < max ? -1 : (int)n;
}

static const char *macs(const uint8_t *m)
{
	static char b[2][18];
	static int i;

	i ^= 1;
	sprintf(b[i], "%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4], m[5]);
	return b[i];
}

static void set_state(enum st s)
{
	if (W.st != s)
		L("state %s -> %s", st_name[W.st], st_name[s]);
	W.st = s;
}

/* ---- the chip side: commands, events, data ---- */

static void dispatch(const struct pk *k, void *arg);

static void unmatched(const struct pk *k)
{
	dispatch(k, NULL);
}

/* one sprdwl command, waits up to ms for its answer (other packets are handled meanwhile) */
static int wl_cmd(int mode, unsigned id, const void *pl, size_t n, int ms)
{
	uint8_t msg[256];
	uint16_t len = 12 + n;
	long end = now_ms() + ms;
	int r;

	if (n > sizeof(msg) - 12)
		return -EMSGSIZE;
	memset(msg, 0, 12);
	msg[0] = 0x10 | (mode & 7) << 5;
	msg[1] = id;
	memcpy(msg + 2, &len, 2);
	if (n)
		memcpy(msg + 12, pl, n);
	W.want_id = id;
	W.got = 0;
	r = pk_send(PT_WIFI, 0, msg, len);
	if (r < 0) {
		L("cmd %u: send: %s", id, strerror(-r));
		if (wake() == 0)
			r = pk_send(PT_WIFI, 0, msg, len);
		if (r < 0)
			return r;
	}
	while (!W.got && now_ms() < end) {
		r = rx_once(dispatch, NULL, 0);
		if (r < 0)
			return r;
		if (!r)
			usleep(2000);
	}
	W.want_id = 0;
	if (!W.got) {
		L("cmd %u: no answer in %d ms", id, ms);
		return -ETIMEDOUT;
	}
	if (W.astatus)
		L("cmd %u: status %d", id, W.astatus);
	return W.astatus ? -EIO : 0;
}

/*
 * Data frames: 8-byte sprdwl data header, 2 bytes the header's "offset"
 * says to skip, then the Ethernet frame (stock 0x885df3d8: byte 0 type 2 |
 * mode << 5, byte 1 offset 2 | normal data, u16 total length, byte 7 =
 * which credit pool paid). Packet type 2 subtype 1. Several frames go in one
 * SDIO write.
 */
static uint8_t txb[WCN_IO_MAX];
static size_t txn;

static int credit_take(uint8_t *pool)
{
	if (!W.cred_seen) {
		*pool = 0;
		return 1;
	}
	if (W.cred[0] > 0) {
		W.cred[0]--;
		*pool = 0;
		return 1;
	}
	if (W.cred[1] > 0) {
		W.cred[1]--;
		*pool = 1;
		return 1;
	}
	return 0;
}

static int data_flush(void)
{
	uint32_t eof = 0x800000;
	int r;

	if (!txn)
		return 0;
	memcpy(txb + txn, &eof, 4);
	r = pt(txb, txn + 4, 1);
	if (r < 0)
		L("data tx: %s", strerror(-r));
	txn = 0;
	return r;
}

static int data_queue(const uint8_t *frame, size_t len)
{
	uint8_t h[10] = { 0x02 | MODE_STA << 5, 0x02 };
	uint32_t ph;
	uint16_t tl = 10 + len;

	if (len > 1600)
		return -EMSGSIZE;
	if (!credit_take(&h[7]))
		return -EAGAIN;
	if (txn + 4 + ((tl + 3) & ~3u) + 4 > sizeof(txb))
		data_flush();
	memcpy(h + 2, &tl, 2);
	ph = (uint32_t)PT_WIFI << 28 | 1u << 24 | (uint32_t)tl << 7;
	memcpy(txb + txn, &ph, 4);
	memcpy(txb + txn + 4, h, 10);
	memcpy(txb + txn + 14, frame, len);
	memset(txb + txn + 4 + tl, 0, ((tl + 3) & ~3u) - tl);
	txn += 4 + ((tl + 3) & ~3u);
	W.txp++;
	return 0;
}

static void eapol_rx(const uint8_t *f, size_t len);
static void scan_frame(const uint8_t *f, size_t fl, const uint8_t *tr, unsigned tl);

static void data_rx(const uint8_t *p, size_t len)
{
	unsigned off = p[1] & 0x1f, type = p[1] & 0xe0;
	uint16_t pl;
	const uint8_t *f;
	size_t fl;

	memcpy(&pl, p + 2, 2);
	if (pl && pl < len)
		len = pl;
	if (len < 8 + off + 14)
		return;
	f = p + 8 + off;
	fl = len - 8 - off;
	if (type == 0x40 && len >= 8 + 24 + 12) {
		/* management frames the firmware hands up during a scan: 8-byte header,
		   the 802.11 frame, then a short trailer (low 5 bits of byte 1) */
		scan_frame(p + 8, len - 8 - off, p + len - off, off);
		return;
	}
	if (type) {
		char t[48];

		snprintf(t, sizeof(t), "data type 0x%02x", type);
		hexdump(t, p, len < 64 ? len : 64);
		return;
	}
	W.rxp++;
	W.act_until = now_ms() + 1000;
	if (f[12] == 0x88 && f[13] == 0x8e) {
		eapol_rx(f, fl);
		return;
	}
	if (W.tap >= 0 && write(W.tap, f, fl) < 0 && errno != EAGAIN)
		L("tap write: %s", strerror(errno));
}

static void scan_result(const uint8_t *p, size_t len);
static void ev_connect(const uint8_t *p, size_t len);
static void ev_disconnect(unsigned reason);

static void dispatch(const struct pk *k, void *arg)
{
	const uint8_t *p = k->p;
	size_t len = k->len;
	unsigned t;

	(void)arg;
	if (k->type == 3) {	/* the firmware's log */
		if (k->sub == 3 || verbose)
			printf("fw log: %.*s\n", (int)len, (const char *)p);
		return;
	}
	if (k->type != PT_WIFI || len < 4) {
		show(k, NULL);
		return;
	}
	t = p[0] & 7;
	if (t == 2 && (p[0] & 0x10) && len >= 8) {
		/* data with a credit block at +4 (stock 0x880f6bf8) */
		W.cred[0] += p[4];
		W.cred[1] += p[5];
		W.cred[2] += p[6];
		W.cred_seen = 1;
	}
	if (t == 0) {		/* command answer */
		if (len >= 12 && p[1] == W.want_id) {
			W.astatus = (int8_t)p[8];
			W.alen = len - 12 < sizeof(W.ans) ? len - 12 : sizeof(W.ans);
			memcpy(W.ans, p + 12, W.alen);
			W.got = 1;
		} else if (verbose) {
			hexdump("stray answer", p, len < 32 ? len : 32);
		}
		return;
	}
	if (t == 2) {
		data_rx(p, len);
		return;
	}
	if (t != 1 || len < 12)
		return;
	switch (p[1]) {
	case EVT_FLOWCON:
		if (len >= 15) {
			W.cred[0] += p[12];
			W.cred[1] += p[13];
			W.cred[2] += p[14];
			if (!W.cred_seen || verbose)
				L("credits %d %d %d", W.cred[0], W.cred[1], W.cred[2]);
			W.cred_seen = 1;
		}
		break;
	case EVT_MGMT_FRAME:
		scan_result(p + 12, len - 12);
		break;
	case EVT_SCAN_DONE:
		L("scan done (%u), %d networks", len > 12 ? p[12] : 0, W.nbss);
		W.scan_done = 1;
		if (W.st == S_SCANNING)
			set_state(S_IDLE);
		break;
	case EVT_CONNECT:
		ev_connect(p + 12, len - 12);
		break;
	case EVT_DISCONNECT:
		ev_disconnect(len >= 14 ? (unsigned)(p[12] | p[13] << 8) : 0);
		break;
	default:
		if (verbose)
			hexdump("event", p, len < 48 ? len : 48);
		break;
	}
}

/* ---- scan ---- */

/* the security of a beacon / probe answer from its capability and IEs */
static void parse_ies(struct bss *b, uint16_t cap, const uint8_t *ie, size_t len)
{
	int rsn = 0, wpa = 0, psk = 0, ccmp = 0, sae = 0;

	b->gcipher = 4;
	while (len >= 2 && (size_t)ie[1] + 2 <= len) {
		const uint8_t *d = ie + 2;
		unsigned n = ie[1];

		if (ie[0] == 0 && n <= 32) {
			b->slen = n;
			memcpy(b->ssid, d, n);
		} else if (ie[0] == 3 && n >= 1) {
			b->ch = d[0];
		} else if (ie[0] == 48 && n >= 8) {
			unsigned pc, ac, i;

			rsn = 1;
			b->gcipher = d[5];
			pc = d[6] | d[7] << 8;
			for (i = 0; i < pc && 8 + 4 * i + 4 <= n; i++)
				if (d[8 + 4 * i + 3] == 4)
					ccmp = 1;
			if (8 + 4 * pc + 2 <= n) {
				const uint8_t *a = d + 8 + 4 * pc;

				ac = a[0] | a[1] << 8;
				for (i = 0; i < ac && 8 + 4 * pc + 2 + 4 * i + 4 <= n; i++) {
					if (a[2 + 4 * i + 3] == 2)
						psk = 1;
					if (a[2 + 4 * i + 3] == 8)
						sae = 1;
				}
			}
		} else if (ie[0] == 221 && n >= 4 && d[0] == 0 && d[1] == 0x50 && d[2] == 0xf2 && d[3] == 1) {
			wpa = 1;
		}
		len -= 2 + n;
		ie += 2 + n;
	}
	if (rsn)
		b->sec = psk && ccmp && (b->gcipher == 4 || b->gcipher == 2) ? 1 : sae ? 4 : 4;
	else if (wpa)
		b->sec = 2;
	else if (cap & 0x10)
		b->sec = 3;
	else
		b->sec = 0;
}

static void bss_add(const uint8_t *f, size_t fl, unsigned ch, int8_t rssi)
{
	struct bss b;
	uint16_t cap;
	int i, slot = -1;

	memset(&b, 0, sizeof(b));
	memcpy(b.bssid, f + 16, 6);
	b.ch = ch;
	b.rssi = rssi;
	cap = f[34] | f[35] << 8;
	parse_ies(&b, cap, f + 36, fl - 36);
	b.seen = now_ms();
	for (i = 0; i < W.nbss; i++)
		if (!memcmp(W.bss[i].bssid, b.bssid, 6))
			slot = i;
	if (slot < 0) {
		if (W.nbss < (int)(sizeof(W.bss) / sizeof(W.bss[0]))) {
			slot = W.nbss++;
		} else {	/* replace the weakest */
			slot = 0;
			for (i = 1; i < W.nbss; i++)
				if (W.bss[i].rssi < W.bss[slot].rssi)
					slot = i;
			if (W.bss[slot].rssi > b.rssi)
				return;
		}
	} else if (W.bss[slot].slen && !b.slen) {
		return;		/* keep the named entry over a hidden one */
	}
	W.bss[slot] = b;
	if (verbose)
		L("bss %s ch %u %d dBm %s '%.*s'", macs(b.bssid), b.ch, b.rssi, sec_name[b.sec], b.slen, b.ssid);
}

/* WIFI_EVENT_MGMT_FRAME (stock 0x885e1b36): {type, channel, signal, ?, bssid[6], u16 len} + frame */
static void scan_result(const uint8_t *p, size_t len)
{
	uint16_t fl;

	if (len < 12 + 36)
		return;
	memcpy(&fl, p + 10, 2);
	if (fl + 12u > len)
		fl = len - 12;
	if (p[0] != 4) {	/* 4 = scan; others are frames for an AP mode we do not run */
		if (verbose)
			L("mgmt frame type %u len %u", p[0], fl);
		return;
	}
	if (fl < 36)
		return;
	bss_add(p + 12, fl, p[1], (int8_t)p[2]);
}

/* the same, from a beacon / probe answer that came up the data path (type 0x40) */
static void scan_frame(const uint8_t *f, size_t fl, const uint8_t *tr, unsigned tl)
{
	/* the trailer starts like WIFI_EVENT_MGMT_FRAME: {type 4 = scan, channel, signal} */
	if (fl < 36 || (f[0] != 0x80 && f[0] != 0x50))
		return;
	bss_add(f, fl, tl >= 3 ? tr[1] : 0, tl >= 3 ? (int8_t)tr[2] : 0);
}

static int scan_start(void)
{
	/* stock 0x885e093e: u32 channel bits (2.4 GHz channel n = bit n-1), u32 0, u16 ssid bytes */
	uint8_t pl[10] = { 0xff, 0x1f };
	int r;

	W.nbss = 0;
	W.scan_done = 0;
	r = wl_cmd(MODE_STA, CMD_SCAN, pl, sizeof(pl), 4000);
	if (r)
		return r;
	/* the scan-done event can come in while we wait for the answer */
	if (W.st == S_IDLE && !W.scan_done)
		set_state(S_SCANNING);
	W.scan_end = now_ms() + 8000;
	return 0;
}

/* ---- saved networks ---- */

static int net_find(const uint8_t *ssid, int slen, uint8_t pmk[32], int *psk)
{
	FILE *f = fopen(NETS_PATH, "r");
	char line[200], want[70];
	int found = 0;

	if (!f)
		return 0;
	hex(want, ssid, slen);
	while (fgets(line, sizeof(line), f)) {
		char *sp = strchr(line, ' ');

		if (!sp)
			continue;
		*sp = 0;
		if (strcmp(line, want))
			continue;
		sp[strcspn(sp + 1, "\r\n") + 1] = 0;
		if (!strcmp(sp + 1, "open")) {
			*psk = 0;
			found = 1;
		} else if (unhexs(sp + 1, pmk, 32) == 32) {
			*psk = 1;
			found = 1;
		}
	}
	fclose(f);
	return found;
}

static void net_save(const uint8_t *ssid, int slen, const uint8_t *pmk, int psk, int remove)
{
	FILE *f = fopen(NETS_PATH, "r"), *o;
	char line[200], want[70], tmp[] = NETS_PATH ".new";

	hex(want, ssid, slen);
	mkdir(DIR_PATH, 0700);
	o = fopen(tmp, "w");
	if (!o)
		return;
	if (!remove) {	/* the newest first: auto connect prefers it on a tie */
		char p[70];

		if (psk)
			hex(p, pmk, 32);
		fprintf(o, "%s %s\n", want, psk ? p : "open");
	}
	while (f && fgets(line, sizeof(line), f)) {
		size_t n = strlen(want);

		if (!strncmp(line, want, n) && line[n] == ' ')
			continue;
		fputs(line, o);
	}
	if (f)
		fclose(f);
	fclose(o);
	chmod(tmp, 0600);
	rename(tmp, NETS_PATH);
}

/* ---- connect ---- */

static void dhcp_stop(void);
static void pmk_cancel(void);

static void fail(const char *why)
{
	int had_pmk = W.pmk_pid > 0;

	pmk_cancel();
	snprintf(W.err, sizeof(W.err), "%s", why);
	L("connect failed: %s", why);
	dhcp_stop();
	if (W.st >= S_CONNECTING && !had_pmk)
		wl_cmd(MODE_STA, CMD_DISCONNECT, (uint8_t[]){ 3, 0 }, 2, 1000);
	set_state(S_IDLE);
	W.next_auto = now_ms() + 60000;
}

static int join(const struct bss *b, const uint8_t *pmk, int psk)
{
	uint8_t c[82];
	int r;

	memset(c, 0, sizeof(c));
	W.cur = *b;
	W.psk = psk;
	if (psk)
		memcpy(W.pmk, pmk, 32);
	W.ptk_ok = 0;
	W.err[0] = 0;
	W.ie_len = 0;
	if (psk) {
		/* our RSN IE, in the association request and in message 2 */
		static const uint8_t rsn[] = { 48, 20, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4,
					       1, 0, 0, 0x0f, 0xac, 2, 0, 0 };

		memcpy(W.ie, rsn, sizeof(rsn));
		W.ie[7] = b->gcipher;
		W.ie_len = sizeof(rsn);
		/* WIFI_CMD_SET_IE (stock 0x885e109a): type 3 = association request, u16 len, IE */
		{
			uint8_t pl[3 + 24];

			pl[0] = 3;
			pl[1] = W.ie_len;
			pl[2] = 0;
			memcpy(pl + 3, W.ie, W.ie_len);
			r = wl_cmd(MODE_STA, CMD_SET_IE, pl, 3 + W.ie_len, 3000);
			if (r)
				L("set ie: %d", r);
		}
	}
	/*
	 * WIFI_CMD_CONNECT, 82 bytes (stock 0x885e09b6): u32 wpa_versions, bssid,
	 * channel, auth type, pairwise | 0x80, group | 0x80, akm | 0x80, mfp,
	 * psk_len, ssid_len, psk[32], ssid[32]. Ciphers are suite types (CCMP 4,
	 * TKIP 2..3), AKM 2 = PSK. psk_len 0: the host does the handshake.
	 */
	c[0] = psk ? 2 : 0;
	memcpy(c + 4, b->bssid, 6);
	c[10] = b->ch;
	c[11] = 0;
	c[12] = psk ? 0x84 : 0x80;
	c[13] = psk ? (b->gcipher == 2 ? 0x83 : 0x84) : 0x80;
	c[14] = psk ? 0x82 : 0x80;
	c[15] = 0;
	c[16] = 0;
	c[17] = b->slen;
	memcpy(c + 50, b->ssid, b->slen);
	L("connect '%.*s' %s ch %u %s", b->slen, b->ssid, macs(b->bssid), b->ch, psk ? "wpa2-psk" : "open");
	set_state(S_CONNECTING);
	W.deadline = now_ms() + 15000;
	r = wl_cmd(MODE_STA, CMD_CONNECT, c, sizeof(c), 3000);
	if (r) {
		fail("the chip refused the connect command");
		return r;
	}
	return 0;
}

static void dhcp_start(void);

/* WIFI_EVENT_CONNECT (stock 0x885e2140 case 0): status, bssid, channel, signal, IEs */
static void ev_connect(const uint8_t *p, size_t len)
{
	if (len < 1)
		return;
	L("connect event: status %u", p[0]);
	if (p[0] == 1 || p[0] == 3 || len < 9) {
		fail("the network did not accept the phone");
		return;
	}
	memcpy(W.cur.bssid, p + 1, 6);
	W.cur.ch = p[7];
	W.cur.rssi = (int8_t)p[8];
	if (W.psk) {
		set_state(S_HANDSHAKE);
		W.deadline = now_ms() + 10000;
	} else {
		dhcp_start();
	}
}

static void ev_disconnect(unsigned reason)
{
	L("disconnected, reason %u", reason);
	if (W.st >= S_CONNECTING) {
		if (W.st == S_HANDSHAKE)
			snprintf(W.err, sizeof(W.err), "wrong password? (reason %u)", reason);
		else if (W.st < S_CONNECTED)
			snprintf(W.err, sizeof(W.err), "dropped (reason %u)", reason);
		dhcp_stop();
		set_state(S_IDLE);
		W.next_auto = now_ms() + 5000;
		if (W.tap >= 0) {
			int on = 0;

			ioctl(W.tap, TUNSETCARRIER, &on);
		}
	}
}

/* ---- WPA2-PSK 4-way and group key handshakes (IEEE 802.11-2016 12.7.6) ---- */

static int key_install(int pairwise, int idx, const uint8_t *key, int klen, int cipher, const uint8_t *rsc)
{
	/* WIFI_CMD_KEY subcommand 3 (stock 0x885e13f2): idx, pairwise, mac, seq[8], cipher, len, key */
	uint8_t pl[19 + 32];

	memset(pl, 0, sizeof(pl));
	pl[0] = 3;
	pl[1] = idx;
	pl[2] = pairwise;
	if (pairwise)
		memcpy(pl + 3, W.cur.bssid, 6);
	if (rsc)
		memcpy(pl + 9, rsc, 8);
	pl[17] = cipher;
	pl[18] = klen;
	memcpy(pl + 19, key, klen);
	return wl_cmd(MODE_STA, CMD_KEY, pl, 19 + klen, 3000);
}

static void rnd(uint8_t *p, size_t n)
{
	int f = open("/dev/urandom", O_RDONLY);

	if (f < 0 || read(f, p, n) != (ssize_t)n) {
		size_t i;

		for (i = 0; i < n; i++)
			p[i] = rand();
	}
	if (f >= 0)
		close(f);
}

static void eapol_send(uint16_t info, const uint8_t *nonce, const uint8_t *kd, size_t kdl)
{
	uint8_t f[14 + 4 + 95 + 32], mic[20];
	uint8_t *e = f + 14, *k = e + 4;
	size_t blen = 95 + kdl;

	memset(f, 0, sizeof(f));
	memcpy(f, W.cur.bssid, 6);
	memcpy(f + 6, W.mac, 6);
	f[12] = 0x88;
	f[13] = 0x8e;
	e[0] = 1;		/* 802.1X-2001: what most supplicants send */
	e[1] = 3;		/* EAPOL-Key */
	e[2] = blen >> 8;
	e[3] = blen;
	k[0] = 2;		/* RSN key descriptor */
	k[1] = info >> 8;
	k[2] = info;
	memcpy(k + 5, W.replay, 8);
	if (nonce)
		memcpy(k + 13, nonce, 32);
	k[93] = kdl >> 8;
	k[94] = kdl;
	if (kdl)
		memcpy(k + 95, kd, kdl);
	hmac_sha1(W.ptk, 16, e, 4 + blen, mic);
	memcpy(k + 77, mic, 16);
	if (data_queue(f, 14 + 4 + blen) == -EAGAIN) {
		W.cred_seen = 0;	/* no credit known: send anyway, the handshake must go out */
		data_queue(f, 14 + 4 + blen);
	}
	data_flush();
}

/* the GTK KDE (dd len 00 0f ac 01 keyid 0 GTK) in decrypted key data */
static int find_gtk(const uint8_t *kd, size_t n, uint8_t *gtk, int *glen, int *idx)
{
	while (n >= 2 && (size_t)kd[1] + 2 <= n) {
		if (kd[0] == 0xdd && kd[1] >= 6 + 16 && kd[2] == 0 && kd[3] == 0x0f && kd[4] == 0xac && kd[5] == 1) {
			*idx = kd[6] & 3;
			*glen = kd[1] - 6;
			if (*glen > 32)
				return -1;
			memcpy(gtk, kd + 8, *glen);
			return 0;
		}
		if (kd[0] == 0xdd && kd[1] == 0)
			break;
		n -= 2 + kd[1];
		kd += 2 + kd[1];
	}
	return -1;
}

static void eapol_rx(const uint8_t *f, size_t len)
{
	const uint8_t *e = f + 14, *k = e + 4;
	uint16_t info, kdl;
	uint8_t mic[20], save[16], kd[256];
	size_t blen;

	if (len < 14 + 4 + 95 || e[1] != 3 || (k[0] != 2 && k[0] != 254))
		return;
	blen = e[2] << 8 | e[3];
	if (blen < 95 || 14 + 4 + blen > len)
		return;
	info = k[1] << 8 | k[2];
	kdl = k[93] << 8 | k[94];
	if (95u + kdl > blen || kdl > sizeof(kd))
		return;
	if (!W.psk) {
		L("eapol on an open network: ignored");
		return;
	}
	if ((info & 7) != 2) {
		fail("the network uses WPA1/TKIP keys (not supported)");
		return;
	}
	if (W.ptk_ok || (info & 0x100)) {
		/* has a MIC: check it with our KCK */
		memcpy(save, k + 77, 16);
		{
			uint8_t tmp[1600];

			if (blen > sizeof(tmp) - 4) {
				L("eapol: oversized body %zu", blen);
				return;
			}
			memcpy(tmp, e, 4 + blen);
			memset(tmp + 4 + 77, 0, 16);
			hmac_sha1(W.ptk, 16, tmp, 4 + blen, mic);
		}
		if (memcmp(mic, save, 16)) {
			L("eapol: bad MIC (info 0x%04x)", info);
			if (W.st == S_HANDSHAKE)
				fail("wrong password");
			return;
		}
	}
	memcpy(W.replay, k + 5, 8);
	if ((info & 0x08) && (info & 0x80) && !(info & 0x100)) {
		/* message 1: ANonce -> PTK, send message 2 with our RSN IE */
		uint8_t data[76];
		const uint8_t *a = W.cur.bssid, *s = W.mac;

		memcpy(W.anonce, k + 13, 32);
		rnd(W.snonce, 32);
		if (memcmp(a, s, 6) < 0) {
			memcpy(data, a, 6);
			memcpy(data + 6, s, 6);
		} else {
			memcpy(data, s, 6);
			memcpy(data + 6, a, 6);
		}
		if (memcmp(W.anonce, W.snonce, 32) < 0) {
			memcpy(data + 12, W.anonce, 32);
			memcpy(data + 44, W.snonce, 32);
		} else {
			memcpy(data + 12, W.snonce, 32);
			memcpy(data + 44, W.anonce, 32);
		}
		prf_sha1(W.pmk, 32, "Pairwise key expansion", data, 76, W.ptk, 48);
		L("eapol 1/4 -> 2/4");
		eapol_send(0x010a, W.snonce, W.ie, W.ie_len);
		set_state(S_HANDSHAKE);
		return;
	}
	if ((info & 0x08) && (info & 0x80) && (info & 0x100)) {
		/* message 3: GTK (encrypted), install the keys after message 4 */
		uint8_t gtk[32], rsc[8];
		int glen = 0, gidx = 1;

		if (memcmp(W.anonce, k + 13, 32)) {
			L("eapol 3/4: ANonce changed");
			return;
		}
		if ((info & 0x1000) && kdl >= 24) {
			if (aes_unwrap(W.ptk + 16, k + 95, kdl, kd)) {
				fail("key data does not decrypt");
				return;
			}
			if (find_gtk(kd, kdl - 8, gtk, &glen, &gidx))
				glen = 0;
		}
		memcpy(rsc, k + 45, 8);
		L("eapol 3/4 -> 4/4 (gtk %d bytes, index %d)", glen, gidx);
		eapol_send(0x030a, NULL, NULL, 0);
		usleep(20000);	/* let message 4 leave unencrypted */
		if (key_install(1, 0, W.ptk + 32, 16, 4, NULL))
			L("pairwise key: refused");
		if (glen && key_install(0, gidx, gtk, glen, W.cur.gcipher == 2 ? 3 : 4, rsc))
			L("group key: refused");
		W.ptk_ok = 1;
		dhcp_start();
		return;
	}
	if (!(info & 0x08) && (info & 0x80) && (info & 0x100)) {
		/* group key message 1 (rekey): install, answer message 2 */
		uint8_t gtk[32], rsc[8];
		int glen = 0, gidx = 1;

		if ((info & 0x1000) && kdl >= 24 && aes_unwrap(W.ptk + 16, k + 95, kdl, kd) == 0 &&
		    find_gtk(kd, kdl - 8, gtk, &glen, &gidx) == 0) {
			memcpy(rsc, k + 45, 8);
			key_install(0, gidx, gtk, glen, W.cur.gcipher == 2 ? 3 : 4, rsc);
			L("group rekey: index %d", gidx);
		}
		eapol_send(0x0302, NULL, NULL, 0);
	}
}

/* ---- routes: Wi-Fi before mobile data ---- */

#define RESOLV		"/etc/resolv.conf"
#define RESOLV_MOBILE	"/run/resolv.mobile"
#define RESOLV_MARK	"# wcnd wlan0"

static int sh(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
static int sh(const char *fmt, ...)
{
	char cmd[300];
	va_list ap;

	va_start(ap, fmt);
	vsnprintf(cmd, sizeof(cmd), fmt, ap);
	va_end(ap);
	return system(cmd);
}

static int resolv_is_ours(void)
{
	char b[256] = "";
	FILE *f = fopen(RESOLV, "r");

	if (f) {
		size_t n = fread(b, 1, sizeof(b) - 1, f);

		b[n] = 0;
		fclose(f);
	}
	return strstr(b, RESOLV_MARK) != NULL;
}

static int is_ipv4(const char *s)
{
	struct in_addr a;

	return s && *s && inet_pton(AF_INET, s, &a) == 1;
}

static int is_mask(const char *s)
{
	char *e;
	unsigned long v;

	if (!s || !*s)
		return 0;
	if (is_ipv4(s))
		return 1;
	v = strtoul(s, &e, 10);
	return *e == 0 && v <= 32;
}

/* default route through wlan0, name servers from DHCP; the mobile ones are kept */
static void route_wifi(const char *gw, const char *dns)
{
	FILE *f;
	char d[200], *t, *sv;

	if (!resolv_is_ours())
		sh("cp " RESOLV " " RESOLV_MOBILE " 2>/dev/null");
	if (is_ipv4(gw))
		sh("/bin/busybox ip route replace default via %s dev " IFNAME, gw);
	if (!dns)
		return;
	f = fopen(RESOLV ".wcnd", "w");
	if (!f)
		return;
	fprintf(f, RESOLV_MARK "\n");
	snprintf(d, sizeof(d), "%s", dns);
	for (t = strtok_r(d, " ", &sv); t; t = strtok_r(NULL, " ", &sv))
		if (is_ipv4(t))
			fprintf(f, "nameserver %s\n", t);
	fprintf(f, "nameserver 1.1.1.1\noptions timeout:2 attempts:2\n");
	fclose(f);
	rename(RESOLV ".wcnd", RESOLV);
}

static int have_mobile(void)
{
	return sh("/bin/busybox ip -4 addr show dev mdm0 2>/dev/null | grep -q inet") == 0;
}

static void route_mobile(void)
{
	sh("/bin/busybox ip route del default dev " IFNAME " 2>/dev/null");
	if (have_mobile())
		sh("/bin/busybox ip route replace default dev mdm0");
	if (resolv_is_ours() && access(RESOLV_MOBILE, R_OK) == 0)
		sh("cp " RESOLV_MOBILE " " RESOLV);
}

/* ---- DHCP (busybox udhcpc, this binary as its script) ---- */

static char self_path[256];

static void dhcp_start(void)
{
	int on = 1;
	pid_t p;

	set_state(S_DHCP);
	W.deadline = now_ms() + 30000;
	if (W.tap >= 0)
		ioctl(W.tap, TUNSETCARRIER, &on);
	net_save(W.cur.ssid, W.cur.slen, W.pmk, W.psk, 0);
	dhcp_stop();
	p = fork();
	if (p == 0) {
		setsid();
		execl("/bin/busybox", "udhcpc", "-f", "-i", IFNAME, "-s", self_path, "-t", "6", "-T", "3",
		      "-A", "20", "-x", "hostname:weaverphone", (char *)NULL);
		_exit(127);
	}
	W.dhcp = p > 0 ? p : 0;
}

static void dhcp_stop(void)
{
	if (W.dhcp > 0) {
		int i;

		kill(W.dhcp, SIGTERM);
		for (i = 0; i < 20; i++) {
			if (waitpid(W.dhcp, NULL, WNOHANG) == W.dhcp)
				break;
			usleep(50000);
		}
		if (i == 20) {
			kill(W.dhcp, SIGKILL);
			waitpid(W.dhcp, NULL, 0);
		}
		W.dhcp = 0;
	}
	if (W.ip[0])
		sh("/bin/busybox ip addr flush dev " IFNAME " 2>/dev/null");
	W.ip[0] = 0;
	W.gw[0] = 0;
	route_mobile();
}

static int send_line(const char *line)
{
	struct sockaddr_un a = { .sun_family = AF_UNIX };
	int s = socket(AF_UNIX, SOCK_STREAM, 0);

	strcpy(a.sun_path, SOCK_PATH);
	if (s < 0 || connect(s, (struct sockaddr *)&a, sizeof(a)) < 0) {
		if (s >= 0)
			close(s);
		return -1;
	}
	if (write(s, line, strlen(line)) < 0) {
		close(s);
		return -1;
	}
	return s;
}

/* udhcpc's script: argv[1] = deconfig | bound | renew | leasefail | nak */
static int dhcp_script(const char *what)
{
	const char *ip = getenv("ip"), *mask = getenv("mask"), *router = getenv("router"), *dns = getenv("dns");
	char line[200], gw[20] = "";
	int s;

	if (!strcmp(what, "deconfig")) {
		sh("/bin/busybox ip addr flush dev " IFNAME);
		sh("/bin/busybox ip link set " IFNAME " up");
		return 0;
	}
	if (strcmp(what, "bound") && strcmp(what, "renew"))
		return 0;
	if (!is_ipv4(ip))
		return 1;
	if (!strcmp(what, "bound"))
		sh("/bin/busybox ip addr flush dev " IFNAME);
	sh("/bin/busybox ip addr replace %s/%s dev " IFNAME, ip, is_mask(mask) ? mask : "24");
	if (router && sscanf(router, "%19s", gw) == 1 && !is_ipv4(gw))
		gw[0] = 0;
	route_wifi(gw, dns ? dns : "");
	snprintf(line, sizeof(line), "dhcp %s %s\n", ip, gw[0] ? gw : "-");
	s = send_line(line);
	if (s >= 0)
		close(s);
	return 0;
}

/* ---- the interface: TAP "wlan0" ---- */

static int tap_open(void)
{
	struct ifreq ifr;
	int f = open("/dev/net/tun", O_RDWR | O_NONBLOCK | O_CLOEXEC), s, off = 0;

	if (f < 0)
		return -errno;
	memset(&ifr, 0, sizeof(ifr));
	ifr.ifr_flags = IFF_TAP | IFF_NO_PI;
	strcpy(ifr.ifr_name, IFNAME);
	if (ioctl(f, TUNSETIFF, &ifr) < 0) {
		int e = errno;

		close(f);
		return -e;
	}
	s = socket(AF_INET, SOCK_DGRAM, 0);
	memset(&ifr, 0, sizeof(ifr));
	strcpy(ifr.ifr_name, IFNAME);
	ifr.ifr_hwaddr.sa_family = 1;	/* ARPHRD_ETHER */
	memcpy(ifr.ifr_hwaddr.sa_data, W.mac, 6);
	if (ioctl(s, SIOCSIFHWADDR, &ifr) < 0)
		L("set mac: %s", strerror(errno));
	ifr.ifr_mtu = 1500;
	ioctl(s, SIOCSIFMTU, &ifr);
	if (ioctl(s, SIOCGIFFLAGS, &ifr) == 0) {
		ifr.ifr_flags |= IFF_UP;
		ioctl(s, SIOCSIFFLAGS, &ifr);
	}
	close(s);
	ioctl(f, TUNSETCARRIER, &off);
	return f;
}

/* frames Linux sends out of wlan0 -> the chip, while credits last */
static void tap_pump(void)
{
	uint8_t f[1600];
	int i;

	if (W.tap < 0 || W.st < S_DHCP)
		return;
	for (i = 0; i < 16; i++) {
		ssize_t n;

		if (W.cred_seen && W.cred[0] <= 0 && W.cred[1] <= 0)
			break;
		n = read(W.tap, f, sizeof(f));
		if (n <= 0)
			break;
		if (n < 14)
			continue;
		if (data_queue(f, n) < 0)
			break;
		W.act_until = now_ms() + 1000;
	}
	data_flush();
}

/* ---- status and control ---- */

static void status_text(char *o, size_t max)
{
	char sh_[70];
	size_t n;

	hex(sh_, W.cur.ssid, W.cur.slen);
	n = snprintf(o, max, "state %s\nmac %s\n", st_name[W.st], macs(W.mac));
	if (W.st >= S_CONNECTING)
		n += snprintf(o + n, max - n, "ssid %s\nname %.*s\nbssid %s\nchannel %u\nrssi %d\nsec %s\n", sh_,
			      W.cur.slen, W.cur.ssid, macs(W.cur.bssid), W.cur.ch, W.cur.rssi,
			      W.psk ? "wpa2" : "open");
	if (W.ip[0])
		n += snprintf(o + n, max - n, "ip %s\ngateway %s\n", W.ip, W.gw);
	n += snprintf(o + n, max - n, "packets %ld %ld\n", W.txp, W.rxp);
	if (W.err[0])
		snprintf(o + n, max - n, "error %s\n", W.err);
}

static int screen_asleep(void)
{
	static long checked;
	static int cached;
	long t = now_ms();

	if (checked && t - checked < 2000)
		return cached;
	checked = t;
	cached = 0;
	{
		int bfd = open("/sys/class/backlight/ums9117-bl/brightness", O_RDONLY);

		if (bfd >= 0) {
			char b[16];
			ssize_t n = read(bfd, b, sizeof(b) - 1);

			close(bfd);
			if (n > 0) {
				b[n] = 0;
				cached = atoi(b) == 0;
			}
		}
	}
	return cached;
}

static void status_file(void)
{
	static char prev[600];
	static int have_prev;
	char b[600];
	FILE *f;

	status_text(b, sizeof(b));
	if (have_prev && !strcmp(b, prev))
		return;
	f = fopen(STATE_PATH ".new", "w");
	if (!f)
		return;
	fputs(b, f);
	fclose(f);
	if (rename(STATE_PATH ".new", STATE_PATH) == 0) {
		strcpy(prev, b);
		have_prev = 1;
	}
}

static void results_text(int c)
{
	int i, j, order[64];
	char line[160], sh_[70];

	for (i = 0; i < W.nbss; i++)
		order[i] = i;
	for (i = 1; i < W.nbss; i++)	/* strongest first */
		for (j = i; j > 0 && W.bss[order[j]].rssi > W.bss[order[j - 1]].rssi; j--) {
			int t = order[j];

			order[j] = order[j - 1];
			order[j - 1] = t;
		}
	for (i = 0; i < W.nbss; i++) {
		struct bss *b = &W.bss[order[i]];
		uint8_t pmk[32];
		int psk, saved;

		if (!b->slen)
			continue;	/* hidden network */
		saved = net_find(b->ssid, b->slen, pmk, &psk);
		hex(sh_, b->ssid, b->slen);
		snprintf(line, sizeof(line), "bss %s %u %d %s %s%s\n", macs(b->bssid), b->ch, b->rssi,
			 sec_name[b->sec], sh_, saved ? " saved" : "");
		if (write(c, line, strlen(line)) < 0)
			return;
	}
}

static struct bss *best_for(const uint8_t *ssid, int slen)
{
	struct bss *best = NULL;
	int i;

	for (i = 0; i < W.nbss; i++) {
		struct bss *b = &W.bss[i];

		if (b->slen == slen && !memcmp(b->ssid, ssid, slen) && (!best || b->rssi > best->rssi))
			best = b;
	}
	return best;
}

static void pmk_cancel(void)
{
	if (W.pmk_fd >= 0) {
		close(W.pmk_fd);
		W.pmk_fd = -1;
	}
	if (W.pmk_pid > 0) {
		kill(W.pmk_pid, SIGKILL);
		waitpid(W.pmk_pid, NULL, 0);
		W.pmk_pid = 0;
	}
	memset(W.pmk_buf, 0, sizeof(W.pmk_buf));
	W.pmk_got = 0;
}

static int pmk_start(const struct bss *b, const char *pass, const uint8_t *ssid, int slen)
{
	int fds[2];
	pid_t p;

	if (pipe(fds) < 0)
		return -1;
	p = fork();
	if (p < 0) {
		close(fds[0]);
		close(fds[1]);
		return -1;
	}
	if (p == 0) {
		uint8_t pmk[32];
		size_t off = 0;

		close(fds[0]);
		if (W.lsock >= 0)
			close(W.lsock);
		if (W.tap >= 0)
			close(W.tap);
		if (fd >= 0)
			close(fd);
		signal(SIGTERM, SIG_DFL);
		signal(SIGINT, SIG_DFL);
		if (nice(10) < 0) {
			/* best-effort priority reduction */
		}
		wpa_pmk(pass, ssid, (size_t)slen, pmk);
		while (off < sizeof(pmk)) {
			ssize_t n = write(fds[1], pmk + off, sizeof(pmk) - off);

			if (n > 0)
				off += (size_t)n;
			else if (n < 0 && errno == EINTR)
				continue;
			else
				break;
		}
		memset(pmk, 0, sizeof(pmk));
		close(fds[1]);
		_exit(off == sizeof(pmk) ? 0 : 1);
	}
	close(fds[1]);
	fcntl(fds[0], F_SETFL, O_NONBLOCK);
	W.pmk_pid = p;
	W.pmk_fd = fds[0];
	W.pmk_bss = *b;
	W.pmk_got = 0;
	W.cur = *b;
	W.psk = 1;
	W.ptk_ok = 0;
	W.err[0] = 0;
	set_state(S_CONNECTING);
	W.deadline = now_ms() + 20000;
	return 0;
}

static void pmk_poll_read(void)
{
	ssize_t n;
	int st = 0;
	uint8_t pmk[32];
	struct bss b;

	while (W.pmk_got < sizeof(W.pmk_buf)) {
		n = read(W.pmk_fd, W.pmk_buf + W.pmk_got, sizeof(W.pmk_buf) - W.pmk_got);
		if (n > 0) {
			W.pmk_got += (size_t)n;
		} else if (n < 0 && errno == EINTR) {
			continue;
		} else if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
			return;
		} else {
			break;
		}
	}
	close(W.pmk_fd);
	W.pmk_fd = -1;
	if (W.pmk_pid > 0) {
		waitpid(W.pmk_pid, &st, 0);
		W.pmk_pid = 0;
	}
	if (W.pmk_got == sizeof(pmk) && WIFEXITED(st) && WEXITSTATUS(st) == 0) {
		memcpy(pmk, W.pmk_buf, sizeof(pmk));
		b = W.pmk_bss;
		memset(W.pmk_buf, 0, sizeof(W.pmk_buf));
		W.pmk_got = 0;
		join(&b, pmk, 1);
		memset(pmk, 0, sizeof(pmk));
	} else {
		memset(W.pmk_buf, 0, sizeof(W.pmk_buf));
		W.pmk_got = 0;
		fail("key derivation failed");
	}
	status_file();
}

static void drop_link(int ms)
{
	int had_pmk = W.pmk_pid > 0;

	pmk_cancel();
	if (W.st >= S_CONNECTING && !had_pmk)
		wl_cmd(MODE_STA, CMD_DISCONNECT, (uint8_t[]){ 3, 0 }, 2, ms);
	dhcp_stop();
	if (W.tap >= 0) {
		int off = 0;

		ioctl(W.tap, TUNSETCARRIER, &off);
	}
	set_state(S_IDLE);
}

static void wifi_off(void)
{
	drop_link(1000);
	if (fd >= 0 && W.st != S_OFF)
		wl_cmd(MODE_STA, CMD_CLOSE, (uint8_t[]){ MODE_STA }, 1, 2000);
	if (fd >= 0 && !W.fm_on) {
		uint32_t v = WCN_POWER_OFF;

		ioctl(fd, WCN_IOC_POWER, &v);
	}
	if (W.tap >= 0) {
		close(W.tap);
		W.tap = -1;
	}
	if (W.lsock >= 0) {
		close(W.lsock);
		W.lsock = -1;
	}
	if (fd >= 0) {
		close(fd);
		fd = -1;
	}
	unlink(SOCK_PATH);
	set_state(S_OFF);
	status_file();
	L("wifi off");
}

static void req_connect(char *arg, char *out, size_t max)
{
	uint8_t ssid[32], pmk[32];
	char *pw = strchr(arg, ' '), pass[64];
	int slen, psk = 0, need_pbkdf2 = 0;
	struct bss *b;

	memset(pass, 0, sizeof(pass));
	if (pw)
		*pw++ = 0;
	slen = unhexs(arg, ssid, 32);
	b = slen > 0 ? best_for(ssid, slen) : NULL;
	if (slen <= 0) {
		snprintf(out, max, "error bad ssid\n");
	} else if (!b) {
		snprintf(out, max, "error not in the last scan\n");
	} else if (b->sec != 0 && b->sec != 1) {
		snprintf(out, max, "error %s networks are not supported\n", sec_name[b->sec]);
	} else if (b->sec == 1 && pw && *pw) {
		int pl = strlen(pw) > 126 ? -1 : unhexs(pw, (uint8_t *)pass, 63);

		if (pl < 8) {
			snprintf(out, max, "error the password needs 8 to 63 characters\n");
		} else {
			pass[pl] = 0;
			psk = 1;
			need_pbkdf2 = 1;
		}
	} else if (b->sec == 1 && !net_find(ssid, slen, pmk, &psk)) {
		snprintf(out, max, "error password needed\n");
	}
	if (!out[0]) {
		drop_link(1000);
		if (need_pbkdf2) {
			if (pmk_start(b, pass, ssid, slen) == 0) {
				snprintf(out, max, "ok\n");
			} else {
				wpa_pmk(pass, ssid, slen, pmk);
				snprintf(out, max, join(b, pmk, 1) ? "error %s\n" : "ok\n", W.err);
			}
		} else {
			snprintf(out, max, join(b, pmk, psk) ? "error %s\n" : "ok\n", W.err);
		}
	}
	memset(pass, 0, sizeof(pass));
	memset(pmk, 0, sizeof(pmk));
}

/* fm / bt from wcnctl while we own the chip: the output goes to the caller */
static void req_wcnctl(int c, char *arg)
{
	char *av[8], *t;
	int ac = 0, saved = dup(1), r;

	for (t = strtok(arg, " "); t && ac < 8; t = strtok(NULL, " "))
		av[ac++] = t;
	fflush(stdout);
	dup2(c, 1);
	if (ac && !strcmp(av[0], "fm")) {
		r = cmd_fm(ac - 1, av + 1);
		if (ac > 1 && (!strcmp(av[1], "open") || !strcmp(av[1], "play")) && r == 0)
			W.fm_on = 1;
		else if (ac > 1 && (!strcmp(av[1], "close") || !strcmp(av[1], "stop")))
			W.fm_on = 0;
	} else if (ac && !strcmp(av[0], "bt")) {
		r = cmd_bt(ac - 1, av + 1);
	} else {
		r = 2, printf("wcnd: only fm and bt\n");
	}
	printf("wcnctl-rc %d\n", r ? 1 : 0);
	fflush(stdout);
	dup2(saved, 1);
	close(saved);
}

/* one request: "status", "scan", "results", "connect SSIDHEX [PASSHEX]", ... */
static void request(int c, char *line)
{
	char out[600], *arg;
	int r = 0;

	line[strcspn(line, "\r\n")] = 0;
	arg = strchr(line, ' ');
	if (arg)
		*arg++ = 0;
	out[0] = 0;
	if (!strcmp(line, "status")) {
		status_text(out, sizeof(out));
	} else if (!strcmp(line, "scan")) {
		if (W.st == S_CONNECTING || W.st == S_HANDSHAKE) {
			snprintf(out, sizeof(out), "busy\n");
		} else {
			r = scan_start();
			snprintf(out, sizeof(out), r ? "error scan %d\n" : "ok\n", r);
		}
	} else if (!strcmp(line, "results")) {
		snprintf(out, sizeof(out), "done %d\n", W.scan_done);
		if (write(c, out, strlen(out)) < 0)
			return;
		results_text(c);
		out[0] = 0;
	} else if (!strcmp(line, "connect") && arg) {
		req_connect(arg, out, sizeof(out));
	} else if (!strcmp(line, "disconnect")) {
		drop_link(2000);
		W.next_auto = now_ms() + 600000;	/* the owner said so: no auto connect for 10 min */
		snprintf(out, sizeof(out), "ok\n");
	} else if (!strcmp(line, "forget") && arg) {
		uint8_t ssid[32];
		int slen = unhexs(arg, ssid, 32);

		if (slen > 0) {
			net_save(ssid, slen, NULL, 0, 1);
			if (W.st >= S_CONNECTING && W.cur.slen == slen && !memcmp(W.cur.ssid, ssid, slen))
				drop_link(2000);
		}
		snprintf(out, sizeof(out), slen > 0 ? "ok\n" : "error bad ssid\n");
	} else if (!strcmp(line, "saved")) {
		FILE *f = fopen(NETS_PATH, "r");
		char l[200], o2[120];

		while (f && fgets(l, sizeof(l), f)) {
			char *sp = strchr(l, ' ');

			if (!sp)
				continue;
			*sp = 0;
			snprintf(o2, sizeof(o2), "saved %.70s %s\n", l, strncmp(sp + 1, "open", 4) ? "wpa2" : "open");
			if (write(c, o2, strlen(o2)) < 0)
				break;
		}
		if (f)
			fclose(f);
	} else if (!strcmp(line, "dhcp") && arg) {
		char ip[20] = "", gw[20] = "";
		struct in_addr a;

		sscanf(arg, "%19s %19s", ip, gw);
		snprintf(W.ip, sizeof(W.ip), "%s", ip);
		snprintf(W.gw, sizeof(W.gw), "%s", strcmp(gw, "-") ? gw : "");
		if (W.st == S_DHCP) {
			set_state(S_CONNECTED);
			W.err[0] = 0;
			if (inet_aton(ip, &a))	/* WIFI_CMD_NOTIFY_IP_ACQUIRED: 4 bytes */
				wl_cmd(MODE_STA, CMD_NOTIFY_IP, &a.s_addr, 4, 2000);
			L("online: %s via %s", W.ip, W.gw);
		}
		snprintf(out, sizeof(out), "ok\n");
	} else if (!strcmp(line, "down")) {
		if (write(c, "ok\n", 3) < 0)
			r = 0;
		close(c);
		wifi_off();
		exit(0);
	} else if (!strcmp(line, "wcnctl") && arg) {
		req_wcnctl(c, arg);
	} else {
		snprintf(out, sizeof(out), "error unknown request\n");
	}
	if (out[0] && write(c, out, strlen(out)) < 0)
		L("reply: %s", strerror(errno));
	status_file();
}

/* a random, locally administered MAC, kept on the card */
static void load_mac(void)
{
	FILE *f = fopen(MAC_PATH, "r");
	char b[40];

	if (f && fgets(b, sizeof(b), f) &&
	    sscanf(b, "%hhx:%hhx:%hhx:%hhx:%hhx:%hhx", &W.mac[0], &W.mac[1], &W.mac[2], &W.mac[3], &W.mac[4],
		   &W.mac[5]) == 6) {
		fclose(f);
		return;
	}
	if (f)
		fclose(f);
	rnd(W.mac, 6);
	W.mac[0] = (W.mac[0] & 0xfc) | 0x02;
	mkdir(DIR_PATH, 0700);
	f = fopen(MAC_PATH, "w");
	if (f) {
		fprintf(f, "%s\n", macs(W.mac));
		fclose(f);
	}
}

static int wifi_on(void)
{
	uint8_t pl[8];
	uint32_t v[5];
	int r;

	r = chip_up();
	if (r) {
		L("chip not up: %s", strerror(-r));
		return r;
	}
	r = wl_cmd(0, CMD_GET_INFO, NULL, 0, 3000);
	if (r)
		return r;
	memcpy(v, W.ans, sizeof(v));
	L("wifi: chip model 0x%x version 0x%x firmware %u capabilities 0x%x", v[0], v[1], v[2], v[4]);
	/* WIFI_CMD_OPEN (stock 0x885e0f9c): mode, 0, mac */
	pl[0] = MODE_STA;
	pl[1] = 0;
	memcpy(pl + 2, W.mac, 6);
	r = wl_cmd(MODE_STA, CMD_OPEN, pl, 8, 3000);
	if (r)
		return r;
	set_state(S_IDLE);
	return 0;
}

static void auto_connect(long t)
{
	struct bss *best = NULL;
	uint8_t pmk[32];
	int i, psk;

	if (!W.scan_done) {
		W.next_auto = t + (scan_start() == 0 ? 9000 : 60000);
		return;
	}
	/* the strongest saved network of the last scan */
	for (i = 0; i < W.nbss; i++) {
		struct bss *b = &W.bss[i];

		if (b->slen && b->sec <= 1 && t - b->seen < 60000 && net_find(b->ssid, b->slen, pmk, &psk) &&
		    (!best || b->rssi > best->rssi))
			best = b;
	}
	W.scan_done = 0;
	W.next_auto = t + 60000;
	if (best && net_find(best->ssid, best->slen, pmk, &psk))
		join(best, pmk, psk);
	memset(pmk, 0, sizeof(pmk));
}

static void timers(void)
{
	long t = now_ms();
	int asleep = screen_asleep();

	if (W.st == S_SCANNING && t > W.scan_end) {
		L("scan: no done event, %d networks", W.nbss);
		W.scan_done = 1;
		set_state(S_IDLE);
	}
	if ((W.st == S_CONNECTING || W.st == S_HANDSHAKE) && t > W.deadline)
		fail(W.st == S_HANDSHAKE ? "no key exchange (wrong password?)" : "no answer from the network");
	if (W.st == S_DHCP && t > W.deadline) {
		snprintf(W.err, sizeof(W.err), "no address from DHCP yet");
		W.deadline = t + 30000;
	}
	if (W.dhcp > 0 && waitpid(W.dhcp, NULL, WNOHANG) == W.dhcp) {
		L("udhcpc ended");
		W.dhcp = 0;
		if (W.st == S_DHCP || W.st == S_CONNECTED)
			fail("DHCP gave up");
	}
	if (W.st == S_CONNECTED && t > W.next_sta) {
		/* WIFI_CMD_GET_STATION: byte 1 = signal (stock 0x811f21c0).
		 * Skip RSSI polling while the screen is blanked. */
		if (!asleep && wl_cmd(MODE_STA, CMD_GET_STATION, NULL, 0, 2000) == 0 && W.alen >= 2 && W.ans[1])
			W.cur.rssi = (int8_t)W.ans[1];
		W.next_sta = t + (asleep ? 60000 : 10000);
	}
	if (W.st == S_CONNECTED && t > W.next_route) {
		/* phoned may have put the mobile default back: Wi-Fi first */
		if (W.gw[0] && sh("/bin/busybox ip route show default | grep -q " IFNAME) != 0) {
			L("default route was not Wi-Fi: fixed");
			route_wifi(W.gw, NULL);
		}
		W.next_route = t + (asleep ? 60000 : 15000);
	}
	if (W.st == S_IDLE && t > W.next_auto && access(NETS_PATH, R_OK) == 0) {
		if (asleep)
			W.next_auto = t + 180000;
		else
			auto_connect(t);
	}
}

static int daemon_main(void)
{
	struct sockaddr_un a = { .sun_family = AF_UNIX };
	struct sigaction sa;
	long last_status = 0;

	W.tap = -1;
	W.lsock = -1;
	W.pmk_fd = -1;
	signal(SIGPIPE, SIG_IGN);
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = on_stop;
	sigemptyset(&sa.sa_mask);
	sigaction(SIGTERM, &sa, NULL);
	sigaction(SIGINT, &sa, NULL);
	wcn_unmatched = unmatched;
	load_mac();
	W.tap = tap_open();
	if (W.tap < 0) {
		L("tap: %s", strerror(-W.tap));
		if (fd >= 0) {
			close(fd);
			fd = -1;
		}
		return 1;
	}
	if (wifi_on()) {
		snprintf(W.err, sizeof(W.err), "the Wi-Fi chip does not start");
		close(W.tap);
		W.tap = -1;
		if (fd >= 0) {
			uint32_t v = WCN_POWER_OFF;

			ioctl(fd, WCN_IOC_POWER, &v);
			close(fd);
			fd = -1;
		}
		status_file();
		return 1;
	}
	unlink(SOCK_PATH);
	W.lsock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	strcpy(a.sun_path, SOCK_PATH);
	if (W.lsock < 0 || bind(W.lsock, (struct sockaddr *)&a, sizeof(a)) < 0 || listen(W.lsock, 4) < 0) {
		L("socket: %s", strerror(errno));
		wifi_off();
		return 1;
	}
	chmod(SOCK_PATH, 0600);
	L("wifi on, mac %s, " IFNAME, macs(W.mac));
	W.next_auto = now_ms() + 500;
	status_file();
	while (!stop_req) {
		struct pollfd p[3];
		int busy = now_ms() < W.act_until;
		int asleep = !busy && screen_asleep();
		int ms = busy ? 3
			 : W.st == S_CONNECTED ? (asleep ? 150 : 25)
			 : W.st >= S_CONNECTING ? 25
			 : W.st == S_SCANNING ? 20
			 : (asleep ? 500 : 150);
		int np = 0, tap_idx = -1, pmk_idx = -1, i;

		p[np].fd = W.lsock;
		p[np].events = POLLIN;
		p[np].revents = 0;
		np++;
		if (W.st >= S_DHCP && (!W.cred_seen || W.cred[0] > 0 || W.cred[1] > 0)) {
			tap_idx = np;
			p[np].fd = W.tap;
			p[np].events = POLLIN;
			p[np].revents = 0;
			np++;
		}
		if (W.pmk_fd >= 0) {
			pmk_idx = np;
			p[np].fd = W.pmk_fd;
			p[np].events = POLLIN;
			p[np].revents = 0;
			np++;
		}
		if (poll(p, np, ms) < 0) {
			if (errno == EINTR)
				continue;
			break;
		}
		if (stop_req)
			break;
		if (p[0].revents & POLLIN) {
			int c = accept(W.lsock, NULL, NULL);

			if (c >= 0) {
				char line[300];
				ssize_t n = 0;
				struct pollfd cp = { .fd = c, .events = POLLIN };

				if (poll(&cp, 1, 1000) > 0 && (n = read(c, line, sizeof(line) - 1)) > 0) {
					line[n] = 0;
					request(c, line);
				}
				close(c);
			}
		}
		if (pmk_idx >= 0 && (p[pmk_idx].revents & (POLLIN | POLLHUP | POLLERR)))
			pmk_poll_read();
		for (i = 0; i < 8; i++)
			if (rx_once(dispatch, NULL, 0) <= 0)
				break;
		if (tap_idx >= 0 && (p[tap_idx].revents & POLLIN))
			tap_pump();
		timers();
		if (now_ms() - last_status > 5000) {
			status_file();
			last_status = now_ms();
		}
	}
	if (stop_req)
		L("signal %d: shutting down", (int)stop_req);
	wifi_off();
	return 0;
}

static int client(int argc, char **argv)
{
	char line[300];
	size_t n;
	int s, i, scanning = !strcmp(argv[0], "scan");
	ssize_t r;

	int w = snprintf(line, sizeof(line), "%s", argv[0]);
	if (w < 0 || (size_t)w >= sizeof(line) - 2)
		return fprintf(stderr, "wcnd: command too long\n"), 1;
	n = (size_t)w;
	if (!strcmp(argv[0], "connect") || !strcmp(argv[0], "forget")) {
		/* SSID and password as hex: any bytes survive */
		for (i = 1; i < argc && i < 3; i++) {
			const char *v = argv[i];

			if (n >= sizeof(line) - 3)
				break;
			line[n++] = ' ';
			for (; *v && n < sizeof(line) - 3; v++)
				n += sprintf(line + n, "%02x", (unsigned char)*v);
		}
	} else {
		for (i = 1; i < argc; i++) {
			w = snprintf(line + n, sizeof(line) - n, " %s", argv[i]);
			if (w < 0 || (size_t)w >= sizeof(line) - n - 2)
				return fprintf(stderr, "wcnd: command too long\n"), 1;
			n += (size_t)w;
		}
	}
	line[n++] = '\n';
	line[n] = 0;
	s = send_line(line);
	if (s < 0)
		return fprintf(stderr, "wcnd is not running (wcnd daemon)\n"), 1;
	while ((r = read(s, line, sizeof(line))) > 0)
		fwrite(line, 1, r, stdout);
	close(s);
	for (i = 0; scanning && i < 20; i++) {
		char b[8];

		usleep(500000);
		s = send_line("results\n");
		if (s < 0)
			return 1;
		r = read(s, b, 7);
		if (r >= 6 && !strncmp(b, "done 1", 6)) {
			while ((r = read(s, line, sizeof(line))) > 0)
				fwrite(line, 1, r, stdout);
			close(s);
			return 0;
		}
		close(s);
	}
	return 0;
}

int main(int argc, char **argv)
{
	ssize_t n = readlink("/proc/self/exe", self_path, sizeof(self_path) - 1);

	self_path[n > 0 ? n : 0] = 0;
	if (argc > 1 && getenv("interface") &&
	    (!strcmp(argv[1], "bound") || !strcmp(argv[1], "renew") || !strcmp(argv[1], "deconfig") ||
	     !strcmp(argv[1], "leasefail") || !strcmp(argv[1], "nak")))
		return dhcp_script(argv[1]);
	if (argc > 1 && !strcmp(argv[1], "-v")) {
		verbose = 1;
		argv++;
		argc--;
	}
	if (argc < 2) {
		fprintf(stderr, "usage: wcnd [-v] daemon|run|status|scan|results|connect SSID [PASS]|disconnect|"
				"forget SSID|saved|down\n");
		return 2;
	}
	if (!strcmp(argv[1], "daemon") || !strcmp(argv[1], "run")) {
		struct wcn_info i;

		if (argv[1][0] == 'd') {
			struct stat st;
			pid_t p = fork();

			if (p < 0)
				return 1;
			if (p > 0)
				return 0;
			setsid();
			if (stat(LOG_PATH, &st) == 0 && st.st_size >= LOG_MAX)
				rename(LOG_PATH, LOG_PATH ".1");
			if (!freopen(LOG_PATH, "a", stdout) || !freopen("/dev/null", "r", stdin))
				return 1;
			dup2(1, 2);
			is_daemon = 1;
		}
		if (access("/sdcard/.weaveros/wcn/wcn-cal.bin", R_OK) == 0)
			cal_path = "/sdcard/.weaveros/wcn/wcn-cal.bin";
		fd = open("/dev/wcn", O_RDWR | O_CLOEXEC);
		if (fd < 0) {
			L("/dev/wcn: %s", strerror(errno));
			return 1;
		}
		if (ioctl(fd, WCN_IOC_INFO, &i) == 0 && i.version)
			kver = i.version;
		return daemon_main();
	}
	return client(argc - 1, argv + 1);
}
