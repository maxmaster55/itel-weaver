// SPDX-License-Identifier: GPL-2.0-only
/*
 * wcnctl: talk to the Marlin2 Wi-Fi/Bluetooth/FM chip through /dev/wcn
 * (kernel: os/linux/kernel/drivers/itel/ums9117-wcn.c, protocol:
 * docs/connectivity.md). Everything after "firmware started" is here.
 *
 *   wcnctl probe [-v]          the first test after a flash: state, pin,
 *                              firmware load (if not running), handshake,
 *                              BT reset, FM open. Prints what the chip says.
 *   wcnctl info | pin | irq [ms]
 *   wcnctl load FILE [run]     firmware from a file (the SD card) to the chip
 *   wcnctl hold | run | power off|cycle
 *   wcnctl handshake [-c CAL] [-s SAVE]   calibration block + "cp2 is running"
 *                              (files from scripts/wcn-card-files.sh, default
 *                              /sdcard/.weaveros/wcn/{wcn.bin,wcn-cal.bin})
 *   wcnctl peek ADDR [N] | poke ADDR VAL | dump ADDR N FILE   chip memory (direct transfer)
 *   wcnctl r0|r1 ADDR | w0|w1 ADDR VAL    CMD52
 *   wcnctl rx [ms]             read and decode what the chip has queued
 *   wcnctl up                  bring the chip up if it does not answer: power
 *                              cycle, firmware from the card, handshake
 *   wcnctl fm open|close|tune MHZ|seek up|down|mute|unmute|ant long|short|raw CMD HEX
 *   wcnctl fm play MHZ [RATE]  up, FM open, tune, and the audio path to the
 *                              speaker (ums9117-audio sysfs "fm", docs/linux.md)
 *   wcnctl fm stop             audio path off, FM close
 *   wcnctl fm route 0|1|RATE   only the audio path
 *   wcnctl bt reset|version|addr|raw HEX
 *   wcnctl wifi info
 *
 * Numbers take 0x for hex. Options: -v more output, -d DEV (default /dev/wcn).
 */
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "../../kernel/drivers/itel/ums9117-wcn-uapi.h"

#define REG_AHB0	0x60300004u	/* "ahb0": bit 5 set before the calibration block */
#define REG_CHIP_ID	0x603003fcu
#define REG_CP_RESET	0x40060288u
#define CAL_ADDR	0x70040010u
#define CAL_FLAG_ADDR	0x70040000u	/* host -> chip tags */
#define CAL_ALIVE_ADDR	0x70040004u	/* chip -> host tag */
#define CAL_CONF_LEN	616
#define CAL_DATA_LEN	3292
#define CAL_LEN		(CAL_CONF_LEN + CAL_DATA_LEN)	/* 3908 */
#define TAG_ALIVE	0xccccccccu
#define TAG_START_CALI	0xaaaaaaaau
#define TAG_CALI_SAVED	0xbbbbbbbbu

/* function 0 registers of the chip's SDIO block (docs/connectivity.md) */
#define F0_INT_PENDING	0x05
#define F0_AP_INT_EN	0x1c0
#define F0_AP_INT_CLR	0x1d0
#define F0_AP_INT_STAT	0x1f0
#define F0_WAKE		0x1a2
#define F0_SLEEP_REQ	0x1b0
#define F0_CP_STATUS	0x184

#define INT_CALI_DONE	0x01
#define INT_WAKE_ACK	0x02
#define INT_ALLOW_SLEEP	0x04

/* packet header types (docs/connectivity.md) */
#define PT_BT		0	/* subtype 0: BT HCI events in; BT commands go by direct transfer */
#define PT_FM		1	/* subtype 0: FM (HCI vendor 0xfc8c) */
#define PT_WIFI		2	/* subtype 0: command/event, 1: data */
#define BT_TX_ADDR	0x51004000u

static int fd = -1, verbose;
static const char *fw_path = "/sdcard/.weaveros/wcn/wcn.bin", *cal_path;
static unsigned kver = 1;	/* /dev/wcn uapi version (wcn_info.version) */

static long now_ms(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000L + t.tv_nsec / 1000000L;
}

static void die(const char *what)
{
	fprintf(stderr, "wcnctl: %s: %s\n", what, strerror(errno));
	exit(1);
}

static unsigned long num(const char *s)
{
	char *e;
	unsigned long v = strtoul(s, &e, 0);

	if (*s == 0 || *e) {
		fprintf(stderr, "wcnctl: bad number '%s'\n", s);
		exit(2);
	}
	return v;
}

static void hexdump(const char *tag, const uint8_t *p, size_t n)
{
	size_t i;

	printf("%s (%zu):", tag, n);
	for (i = 0; i < n; i++) {
		if (i && i % 32 == 0)
			printf("\n    ");
		printf(" %02x", p[i]);
	}
	printf("\n");
}

static size_t unhex(const char *s, uint8_t *out, size_t max)
{
	size_t n = 0;

	while (*s && n < max) {
		int hi, lo;

		while (*s == ' ' || *s == ':' || *s == ',')
			s++;
		if (!s[0] || !s[1])
			break;
		if (sscanf(s, "%1x%1x", &hi, &lo) != 2) {
			fprintf(stderr, "wcnctl: bad hex near '%s'\n", s);
			exit(2);
		}
		out[n++] = hi << 4 | lo;
		s += 2;
	}
	return n;
}

/* ---- /dev/wcn wrappers ---- */

static int c52(int func, uint32_t addr, int write, int val)
{
	struct wcn_cmd52 c = { .addr = addr, .func = func, .write = write, .val = val };

	if (ioctl(fd, WCN_IOC_CMD52, &c) < 0)
		return -errno;
	return c.val;
}

static int r0(uint32_t a) { return c52(0, a, 0, 0); }
static int w0(uint32_t a, int v) { return c52(0, a, 1, v); }

static int dt1(uint32_t addr, void *buf, uint32_t len, int write)
{
	struct wcn_dt d = { .buf = (uintptr_t)buf, .addr = addr, .len = len, .write = write };

	return ioctl(fd, WCN_IOC_DT, &d) < 0 ? -errno : 0;
}

/*
 * Direct transfer of any length. Kernel uapi version 2 does this the stock
 * way itself (one ioctl). Version 1 used Linux's sdio_memcpy_toio/fromio, which sends a
 * length that is not a multiple of 512 as blocks plus a byte-mode tail and
 * moves the SDIO address of the tail forward by the block part (0x0f + n),
 * which is no longer the direct-transfer port: the chip times out. Stock
 * (sub_886B7D94) sends the tail to the same address 0x0f. Without a kernel
 * change: the block part and the tail are two transfers, each with the chip
 * address set again.
 */
static int dt(uint32_t addr, void *buf, uint32_t len, int write)
{
	uint32_t blk = len & ~511u;
	int r;

	if (kver >= 2 || !blk || blk == len)
		return dt1(addr, buf, len, write);
	r = dt1(addr, buf, blk, write);
	return r ? r : dt1(addr + blk, (uint8_t *)buf + blk, len - blk, write);
}

static int dt_big(uint32_t addr, uint8_t *buf, size_t len, int write)
{
	size_t off = 0;

	while (off < len) {
		size_t n = len - off < WCN_IO_MAX ? len - off : WCN_IO_MAX;
		int r = dt(addr + off, buf + off, n, write);

		if (r)
			return r;
		off += n;
	}
	return 0;
}

static int rd32(uint32_t addr, uint32_t *v)
{
	return dt(addr, v, 4, 0);
}

static int wr32(uint32_t addr, uint32_t v)
{
	return dt(addr, &v, 4, 1);
}

static int pt(void *buf, uint32_t len, int write)
{
	struct wcn_pt p = { .buf = (uintptr_t)buf, .len = len, .write = write };

	return ioctl(fd, WCN_IOC_PT, &p) < 0 ? -errno : 0;
}

static void need(int r, const char *what)
{
	if (r < 0) {
		fprintf(stderr, "wcnctl: %s: %s\n", what, strerror(-r));
		exit(1);
	}
}

/* ---- interrupt events ---- */

static uint32_t take_events(int ms)
{
	struct pollfd p = { .fd = fd, .events = POLLIN };
	uint32_t n = 0;

	if (poll(&p, 1, ms) > 0 && (p.revents & POLLIN) && read(fd, &n, 4) != 4)
		n = 0;
	return n;
}

static void irq_on(void)
{
	uint32_t m = WCN_IRQ_LEVEL_HIGH;

	if (ioctl(fd, WCN_IOC_IRQ, &m) < 0)
		fprintf(stderr, "wcnctl: chip interrupt not available (%s): polling instead\n",
			strerror(errno));
}

/*
 * Wait until one of the bits in @mask shows in the chip's interrupt status
 * (function 0 0x1f0), by the GPIO 18 event or by polling every 20 ms.
 * Acknowledges what it saw. Returns the status or -ETIMEDOUT.
 */
static int wait_status(int mask, int timeout_ms)
{
	long end = now_ms() + timeout_ms;

	for (;;) {
		int st = r0(F0_AP_INT_STAT);

		if (st < 0)
			return st;
		if (st) {
			int clr = r0(F0_AP_INT_CLR);

			if (clr >= 0)
				w0(F0_AP_INT_CLR, clr | st);
			if (verbose)
				printf("  chip status 0x%02x\n", st);
			ioctl(fd, WCN_IOC_IRQ_ARM);
			if (st & mask)
				return st;
		}
		if (now_ms() > end)
			return -ETIMEDOUT;
		take_events(20);
	}
}

/* The chip sleeps when idle: wake it (stock slp_mgr, docs/connectivity.md). */
static int wake(void)
{
	int tries;

	for (tries = 0; tries < 2; tries++) {
		w0(F0_WAKE, 0);
		if (wait_status(INT_WAKE_ACK, 1000) >= 0)
			return 0;
		w0(F0_WAKE, 1);
		usleep(100000);
	}
	return -ETIMEDOUT;
}

/* ---- commands ---- */

static void cmd_info(void)
{
	struct wcn_info i;
	struct wcn_pin p;

	if (ioctl(fd, WCN_IOC_INFO, &i) < 0)
		die("info");
	printf("chip id %08x, firmware %u bytes, cpu %s, uapi %u, state: %s\n", i.chip_id, i.fw_size,
	       i.cpu_running ? "running" : "held", i.version, i.state);
	if (ioctl(fd, WCN_IOC_PIN, &p) == 0)
		printf("GPIO18 level %u ris %u mis %u ie %u, other gpio lines pending 0x%x, "
		       "events %u, irq mode %u requested %u\n",
		       p.level, p.ris, p.mis, p.ie, p.others, p.events, p.mode, p.irq_ok);
	printf("cccr: int-enable 0x%02x int-pending 0x%02x; f0 0x184 0x%02x, 0x1f0 0x%02x\n",
	       r0(0x04), r0(F0_INT_PENDING), r0(F0_CP_STATUS), r0(F0_AP_INT_STAT));
}

static void cmd_irq(int ms)
{
	long end = now_ms() + ms;
	uint32_t n;

	irq_on();
	cmd_info();
	while (now_ms() < end) {
		n = take_events(200);
		if (n) {
			printf("%ld ms: %u event(s), status 0x%02x\n", now_ms() - (end - ms), n,
			       r0(F0_AP_INT_STAT));
			ioctl(fd, WCN_IOC_IRQ_ARM);
		}
	}
	cmd_info();
}

static void cmd_load(const char *file, int run)
{
	FILE *f = fopen(file, "rb");
	uint8_t *buf, *back;
	long n;
	uint32_t v;

	if (!f)
		die(file);
	fseek(f, 0, SEEK_END);
	n = ftell(f);
	rewind(f);
	if (n > 0x90c00)
		n = 0x90c00;	/* what stock downloads */
	buf = malloc(n);
	back = malloc(64);
	if (!buf || !back || fread(buf, 1, n, f) != (size_t)n)
		die("read firmware");
	fclose(f);
	need(rd32(REG_CP_RESET, &v), "reset register");
	printf("reset register %08x, holding the CPU\n", v);
	need(wr32(REG_CP_RESET, v | 1), "hold");
	need(dt_big(0, buf, n, 1), "download");
	need(dt(0, back, 64, 0), "read back");
	if (memcmp(back, buf, 64)) {
		fprintf(stderr, "wcnctl: read back differs\n");
		exit(1);
	}
	printf("firmware: %ld bytes written, start read back\n", n);
	if (run) {
		need(rd32(0x60300150, &v), "sdio priority");
		need(wr32(0x60300150, v | 0x80000000u), "sdio priority");
		need(rd32(REG_CP_RESET, &v), "reset register");
		need(wr32(REG_CP_RESET, v & ~1u), "release");
		printf("CPU released\n");
	}
}

/*
 * The calibration block and the "ready" handshake, as stock does after the
 * start (marlin_write_cali_data 0x883a6370, marlin_read_cali_data
 * 0x883a5cfe, docs/connectivity.md). cal: 3908 bytes (616 config + 3292 calibration).
 */
static int handshake(const char *cal, const char *save)
{
	uint8_t blob[CAL_LEN], res[CAL_DATA_LEN];
	uint32_t v = 0;
	int i, r, st;

	memset(blob, 0, sizeof(blob));
	if (cal) {
		FILE *f = fopen(cal, "rb");

		if (!f || fread(blob, 1, CAL_LEN, f) < CAL_LEN) {
			fprintf(stderr, "wcnctl: %s: need %d bytes\n", cal, CAL_LEN);
			return -1;
		}
		fclose(f);
		printf("calibration block from %s\n", cal);
	} else {
		printf("no calibration file: sending zeros (the chip calibrates from scratch)\n");
	}

	/*
	 * No GPIO 18 interrupt here: polling 0x1f0 is enough (seen on the chip),
	 * and the GPIO block's shared line once stormed 100000 times with no
	 * GPIO 18 status (another, unhandled GPIO line) until the kernel
	 * disabled it. `wcnctl irq` still turns it on for tests.
	 */
	r = rd32(REG_CHIP_ID, &v);
	if (r)
		return printf("chip id read failed: %s\n", strerror(-r)), -1;
	printf("chip id %08x (CPU running?)\n", v);
	need(rd32(REG_AHB0, &v), "ahb0");
	need(wr32(REG_AHB0, v | 0x20), "ahb0");
	need(dt_big(CAL_ADDR, blob, CAL_LEN, 1), "write calibration block");
	printf("calibration block written (%d bytes at 0x%x)\n", CAL_LEN, CAL_ADDR);

	/* stock waits up to 20 x 100 ms for the chip's "alive" tag 0xcccccccc */
	for (i = 0; i < 20; i++) {
		need(rd32(CAL_ALIVE_ADDR, &v), "alive tag");
		if (v == TAG_ALIVE)
			break;
		if (verbose)
			printf("  alive tag %08x, wait %d\n", v, i + 1);
		usleep(100000);
	}
	if (v != TAG_ALIVE)
		printf("alive tag %08x, not 0xcccccccc after 2 s: the firmware may not run\n", v);
	else
		printf("alive tag ok\n");
	need(wr32(CAL_FLAG_ADDR, TAG_START_CALI), "start-calibration tag");
	r = r0(F0_AP_INT_EN);
	if (r >= 0)
		w0(F0_AP_INT_EN, r | 7);
	printf("start tag written, AP interrupt enable 0x%02x, waiting up to 30 s for the chip\n",
	       r0(F0_AP_INT_EN));

	st = wait_status(INT_CALI_DONE, 30000);
	if (st < 0) {
		printf("no \"calibration done\" interrupt within 30 s (status 0x%02x, tag %08x)\n",
		       r0(F0_AP_INT_STAT), (rd32(CAL_FLAG_ADDR, &v), v));
		return -1;
	}
	printf("chip says ready (status 0x%02x)\n", st);
	need(dt(CAL_ADDR, res, CAL_DATA_LEN, 0), "read calibration result");
	if (save) {
		FILE *f = fopen(save, "wb");

		if (f && fwrite(res, 1, CAL_DATA_LEN, f) == CAL_DATA_LEN)
			printf("calibration result saved to %s\n", save);
		if (f)
			fclose(f);
	}
	need(wr32(CAL_FLAG_ADDR, TAG_CALI_SAVED), "saved tag");
	printf("handshake done: \"cp2 is running\"\n");
	return 0;
}

/* ---- packets ---- */

static size_t pk_put(uint8_t *buf, size_t off, unsigned type, unsigned sub, const void *p, size_t len)
{
	uint32_t h = (uint32_t)type << 28 | (sub & 15) << 24 | (uint32_t)len << 7;

	memcpy(buf + off, &h, 4);
	memcpy(buf + off + 4, p, len);
	return off + 4 + ((len + 3) & ~3u);
}

/*
 * One packet, with the end marker; the kernel pads the write to 512 bytes.
 * Stock's host helper (sub_886B7D94) sends whole 512-byte blocks in block
 * mode; a version-1 kernel sends a write of exactly 512 bytes in byte mode
 * (count 0), so for it the write is padded to 1024 (block mode). Version 2
 * sends 512 as one block, as stock.
 */
static int pk_send(unsigned type, unsigned sub, const uint8_t *p, size_t len)
{
	static uint8_t buf[WCN_IO_MAX];
	uint32_t eof = 0x800000;
	size_t n;

	if (len + 8 > sizeof(buf))
		return -EMSGSIZE;
	memset(buf, 0, sizeof(buf));
	n = pk_put(buf, 0, type, sub, p, len);
	memcpy(buf + n, &eof, 4);
	n += 4;
	if (verbose)
		hexdump("tx", buf, n);
	if (kver < 2 && n <= 1024)
		n = 1024;
	return pt(buf, n, 1);
}

static int rd_hint = 2048;

struct pk {
	unsigned type, sub;
	size_t len;
	const uint8_t *p;
};

/*
 * Read what the chip has queued: one function-1 packet-mode read, then the
 * parser of sdiom_rx_parser (stock 0x8818d936): packets {u32 header, payload
 * padded to 4}, an end marker (bit 23), and in the last 8 bytes of the read
 * {used length, size hint for the next read} (stock 0x886b85b8).
 */
static int rx_once(void (*cb)(const struct pk *, void *), void *arg, int force)
{
	static uint8_t buf[WCN_IO_MAX];
	uint32_t used, hint, pos = 0, got = 0;
	static int ien;
	int n = rd_hint, r;

	/*
	 * CCCR 0x05 bit 1 ("function 1 has data") only shows with the SDIO
	 * interrupt enabled in CCCR 0x04 (master + function 1): seen on the
	 * chip, 0x05 stayed 0 with answers queued until 0x04 = 3. Stock's
	 * card stack enables it for its in-band interrupt.
	 */
	if (!ien) {
		r = r0(0x04);
		if (r >= 0 && (r & 3) != 3)
			w0(0x04, r | 3);
		ien = 1;
	}
	if (!force && !(r0(F0_INT_PENDING) & 2))
		return 0;
	r = pt(buf, n, 0);
	if (r < 0)
		return r;
	memcpy(&used, buf + n - 8, 4);
	memcpy(&hint, buf + n - 4, 4);
	if (verbose) {
		hexdump("rx head", buf, n < 64 ? n : 64);
		printf("rx trailer: used %u next %u\n", used, hint);
	}
	if (hint)
		rd_hint = (hint + 8 * ((hint >> 10) + 1) + 575) & ~511u;
	else
		rd_hint = 2048;
	if (rd_hint > WCN_IO_MAX)
		rd_hint = WCN_IO_MAX;
	while (got < used && pos + 4 <= (uint32_t)n - 8) {
		uint32_t h;
		struct pk k;

		memcpy(&h, buf + pos, 4);
		if (h & 0x800000)
			break;
		k.type = h >> 28;
		k.sub = (h >> 24) & 15;
		k.len = (h >> 7) & 0xffff;
		k.p = buf + pos + 4;
		if (k.type == 15) {
			/* padding packet: stock skips it without counting it
			 * (sdiom_rx_parser 0x8818d936); the chip fills with 0xff,
			 * so this is also how the buffer usually ends */
			pos += 4 + ((k.len + 3) & ~3u);
			continue;
		}
		if (k.type > 3 || k.sub > 3 || !k.len || k.len > 0x2800 ||
		    pos + 4 + k.len > (uint32_t)n - 8) {
			printf("rx: bad header %08x at %u (used %u)\n", h, pos, used);
			break;
		}
		cb(&k, arg);
		got += k.len;
		pos += 4 + ((k.len + 3) & ~3u);
	}
	return got ? (int)got : 1;
}

static void show(const struct pk *k, void *arg)
{
	char tag[48];

	(void)arg;
	snprintf(tag, sizeof(tag), "rx type %u sub %u", k->type, k->sub);
	hexdump(tag, k->p, k->len);
}

static void cmd_rx(int ms)
{
	long end = now_ms() + ms;
	int any = 0, r;

	do {
		r = rx_once(show, NULL, ms == 0);
		if (r < 0) {
			printf("rx: %s\n", strerror(-r));
			return;
		}
		any |= r;
		if (!r)
			take_events(10);
	} while (now_ms() < end);
	if (!any)
		printf("rx: nothing queued (int-pending 0x%02x)\n", r0(F0_INT_PENDING));
}

/* wait for one packet of (type, sub); copy its payload into out */
struct want {
	unsigned type, sub;
	int opcode;		/* HCI: only the Command Complete / Status of this opcode */
	uint8_t out[512];
	size_t len;
	int hit;
};

/* H4 event 04 0e len ncmd op_lo op_hi ... or 04 0f len status ncmd op_lo op_hi */
static int hci_answers(const struct pk *k, int op)
{
	const uint8_t *p = k->p;

	if (k->len >= 6 && p[0] == 4 && p[1] == 0x0e)
		return (p[4] | p[5] << 8) == op;
	if (k->len >= 7 && p[0] == 4 && p[1] == 0x0f)
		return (p[5] | p[6] << 8) == op;
	return 0;
}

/* wcnd (Wi-Fi daemon) takes the packets a command did not wait for */
static void (*wcn_unmatched)(const struct pk *k);

static void want_cb(const struct pk *k, void *arg)
{
	struct want *w = arg;
	int match = k->type == w->type && k->sub == w->sub &&
		    (!w->opcode || hci_answers(k, w->opcode));

	if (!match && wcn_unmatched)
		wcn_unmatched(k);
	else if (verbose || !match)
		show(k, NULL);
	if (match && !w->hit) {
		w->len = k->len < sizeof(w->out) ? k->len : sizeof(w->out);
		memcpy(w->out, k->p, w->len);
		w->hit = 1;
	}
}

static int wait_pkt(struct want *w, int ms)
{
	long end = now_ms() + ms;

	w->hit = 0;
	while (now_ms() < end && !w->hit) {
		int r = rx_once(want_cb, w, 0);

		if (r < 0)
			return r;
		if (!r)
			take_events(10);
	}
	return w->hit ? 0 : -ETIMEDOUT;
}

/* "101.1" or "101" MHz -> 100 kHz units (1011), no floating point */
static unsigned mhz10(const char *s)
{
	unsigned whole = 0, tenth = 0;

	while (*s >= '0' && *s <= '9')
		whole = whole * 10 + *s++ - '0';
	if (*s == '.' && s[1] >= '0' && s[1] <= '9')
		tenth = s[1] - '0';
	return whole * 10 + tenth;
}

/* ---- FM (docs/connectivity.md): HCI vendor command 0xfc8c on type 1 / subtype 0 ---- */

static int fm_cmd(unsigned id, const uint8_t *pl, size_t n, uint8_t *resp, size_t *rn)
{
	uint8_t msg[64];
	struct want w = { .type = PT_FM, .sub = 0, .opcode = 0xfc8c };
	int r;

	msg[0] = 0x01;
	msg[1] = 0x8c;
	msg[2] = 0xfc;
	msg[3] = n + 1;
	msg[4] = id;
	if (n)
		memcpy(msg + 5, pl, n);
	r = wake();
	if (r)
		return printf("fm: chip does not wake\n"), r;
	r = pk_send(PT_FM, 0, msg, n + 5);
	if (r < 0)
		return printf("fm: send: %s\n", strerror(-r)), r;
	r = wait_pkt(&w, 2000);
	if (r < 0)
		return printf("fm cmd %u: no answer in 2 s\n", id), r;
	hexdump("fm answer", w.out, w.len);
	/* 04 0e len num opcode(2) status data...: stock copies from byte 6 */
	if (resp && w.len > 6) {
		memcpy(resp, w.out + 6, w.len - 6);
		if (rn)
			*rn = w.len - 6;
	}
	return w.len > 6 && w.out[0] == 4 && w.out[1] == 0x0e ? 0 : -EPROTO;
}

/*
 * The chip answers a wake request only when its firmware runs and the
 * handshake is done. If it does not: power cycle, firmware, handshake (the
 * same steps as `probe`, without the tests).
 */
static const char *chip_fw_path(void)
{
	if (access(fw_path, R_OK) == 0)
		return fw_path;
	if (access("/lib/firmware/itel/wcn.bin", R_OK) == 0)
		return "/lib/firmware/itel/wcn.bin";
	return NULL;
}

static int chip_up(void)
{
	struct wcn_info info;
	const char *fw;
	int r;

	if (ioctl(fd, WCN_IOC_INFO, &info) == 0 && info.cpu_running && wake() == 0)
		return 0;
	fw = chip_fw_path();
	printf("chip does not answer: power cycle, firmware %s, handshake\n", fw ? fw : fw_path);
	if (!fw) {
		printf("no firmware file %s (scripts/wcn-card-files.sh)\n", fw_path);
		return -ENOENT;
	}
	{
		uint32_t v = WCN_POWER_CYCLE;

		if (ioctl(fd, WCN_IOC_POWER, &v) < 0)
			return -errno;
	}
	cmd_load(fw, 1);
	sleep(1);
	r = handshake(cal_path, NULL);
	return r ? -EIO : wake();
}

/* The FM audio path of ums9117-audio (docs/linux.md): "0" off, "1" or a rate on. */
#define FM_ROUTE "/sys/bus/platform/devices/40020000.audio/fm"

static int fm_route(const char *how)
{
	int r = 0, tries;

	/* EBUSY while a sound plays; the interface keeps the PCM 2 s after one */
	for (tries = 0; tries < 40; tries++) {
		int fdr = open(FM_ROUTE, O_WRONLY);

		if (fdr < 0)
			return printf("fm route: %s: %s (this kernel has no FM audio path)\n", FM_ROUTE,
				      strerror(errno)), -errno;
		r = write(fdr, how, strlen(how)) < 0 ? -errno : 0;
		close(fdr);
		if (r != -EBUSY)
			break;
		usleep(100000);
	}
	if (r)
		printf("fm route %s: %s\n", how, strerror(-r));
	else
		printf("fm route: %s\n", how);
	return r;
}

static int fm_tune(unsigned f, uint8_t *resp, size_t *rn)
{
	uint8_t pl[4];
	int r;

	pl[0] = 1;
	fm_cmd(2, pl, 1, resp, rn);			/* mute while tuning, as stock */
	pl[0] = (f * 10) & 0xff;			/* 10 kHz units, little endian */
	pl[1] = (f * 10) >> 8;
	r = fm_cmd(1, pl, 2, resp, rn);
	if (!r && *rn >= 5)
		printf("tuned: status %u rssi %u snr %u freq %u.%02u MHz\n", resp[0], resp[1],
		       resp[2], (resp[3] | resp[4] << 8) / 100, (resp[3] | resp[4] << 8) % 100);
	pl[0] = 0;
	fm_cmd(2, pl, 1, resp, rn);
	return r;
}

static int cmd_fm(int argc, char **argv)
{
	uint8_t pl[16], resp[64];
	size_t rn = 0;
	int r;

	if (argc < 1)
		return fprintf(stderr, "fm open|close|tune MHZ|seek up|down|mute|unmute|ant long|short|raw|"
				"play MHZ [RATE]|stop|route 0|1|RATE\n"), 2;
	if (!strcmp(argv[0], "route") && argc > 1)
		return fm_route(argv[1]) ? 1 : 0;
	if (!strcmp(argv[0], "stop")) {
		fm_route("0");
		pl[0] = 0;
		r = fm_cmd(18, pl, 1, resp, &rn) ? 1 : 0;
#ifndef WCN_LIB
		/* Only power Marlin2 off when wcnd is not using the combo chip for Wi-Fi. */
		if (access("/run/wcnd.sock", F_OK) != 0) {
			uint32_t v = WCN_POWER_OFF;

			ioctl(fd, WCN_IOC_POWER, &v);
		}
#endif
		return r;
	}
	if (!strcmp(argv[0], "play") && argc > 1) {
		unsigned f = mhz10(argv[1]);

		if (f < 875 || f > 1080)
			return fprintf(stderr, "87.5 .. 108.0 MHz\n"), 2;
		r = chip_up();
		if (r) {
			printf("fm play: chip not up: %s\n", strerror(-r));
			goto fm_play_fail;
		}
		pl[0] = 0;
		pl[1] = 1;
		r = fm_cmd(0, pl, 2, resp, &rn);
		if (r) {
			printf("fm play: open failed\n");
			goto fm_play_fail;
		}
		r = fm_tune(f, resp, &rn);
		if (r)
			goto fm_play_fail;
		if (fm_route(argc > 2 ? argv[2] : "1")) {
			pl[0] = 0;
			fm_cmd(18, pl, 1, resp, &rn);
			goto fm_play_fail;
		}
		return 0;
	fm_play_fail:
#ifndef WCN_LIB
		if (access("/run/wcnd.sock", F_OK) != 0) {
			uint32_t v = WCN_POWER_OFF;

			ioctl(fd, WCN_IOC_POWER, &v);
		}
#endif
		return 1;
	}
	if (!strcmp(argv[0], "open")) {
		pl[0] = 0;
		pl[1] = 1;
		return fm_cmd(0, pl, 2, resp, &rn);
	}
	if (!strcmp(argv[0], "close")) {
		pl[0] = 0;
		return fm_cmd(18, pl, 1, resp, &rn);
	}
	if (!strcmp(argv[0], "tune") && argc > 1) {
		unsigned f = mhz10(argv[1]);	/* 100 kHz units */

		if (f < 875 || f > 1080)
			return fprintf(stderr, "87.5 .. 108.0 MHz\n"), 2;
		return fm_tune(f, resp, &rn) ? 1 : 0;
	}
	if (!strcmp(argv[0], "seek") && argc > 1) {
		unsigned f = 875;
		struct want w = { .type = PT_FM, .sub = 0 };

		pl[2] = !strcmp(argv[1], "up") ? 0 : 1;	/* direction byte: 0 up is a guess, see docs/connectivity.md */
		if (argc > 2)
			f = mhz10(argv[2]);
		pl[0] = (f * 10) & 0xff;
		pl[1] = (f * 10) >> 8;
		r = fm_cmd(4, pl, 3, resp, &rn);
		if (r)
			return r;
		/* the result is a vendor event 04 ff len 30 00 ?? ?? freq(2) */
		if (wait_pkt(&w, 15000) == 0 && w.len >= 9 && w.out[1] == 0xff)
			printf("seek found %u.%02u MHz\n", (w.out[7] | w.out[8] << 8) / 100,
			       (w.out[7] | w.out[8] << 8) % 100);
		else
			printf("seek: no result event in 15 s\n");
		return 0;
	}
	if (!strcmp(argv[0], "mute") || !strcmp(argv[0], "unmute")) {
		pl[0] = argv[0][0] == 'm';
		return fm_cmd(2, pl, 1, resp, &rn);
	}
	if (!strcmp(argv[0], "ant") && argc > 1) {
		pl[0] = !strcmp(argv[1], "short");
		return fm_cmd(27, pl, 1, resp, &rn);
	}
	if (!strcmp(argv[0], "raw") && argc > 1) {
		size_t n = argc > 2 ? unhex(argv[2], pl, sizeof(pl)) : 0;

		return fm_cmd(num(argv[1]), pl, n, resp, &rn);
	}
	return fprintf(stderr, "fm: unknown command\n"), 2;
}

/* ---- Bluetooth: H4 commands written by direct transfer to 0x51004000 ---- */

static int bt_cmd(const uint8_t *h4, size_t n)
{
	uint8_t buf[64];
	struct want w = { .type = PT_BT, .sub = 0, .opcode = n > 2 && h4[0] == 1 ? h4[1] | h4[2] << 8 : 0 };
	size_t pad = (n + 7) & ~7u;
	int r;

	memset(buf, 0, sizeof(buf));
	memcpy(buf, h4, n);
	r = wake();
	if (r)
		return printf("bt: chip does not wake\n"), r;
	r = dt(BT_TX_ADDR, buf, pad, 1);
	if (r < 0)
		return printf("bt: write: %s\n", strerror(-r)), r;
	r = wait_pkt(&w, 2000);
	if (r < 0)
		return printf("bt: no answer in 2 s\n"), r;
	hexdump("bt answer", w.out, w.len);
	return 0;
}

static int cmd_bt(int argc, char **argv)
{
	static const uint8_t reset[] = { 1, 0x03, 0x0c, 0 };
	static const uint8_t version[] = { 1, 0x01, 0x10, 0 };
	static const uint8_t addr[] = { 1, 0x09, 0x10, 0 };
	uint8_t raw[64];

	if (argc < 1)
		return fprintf(stderr, "bt reset|version|addr|raw HEX\n"), 2;
	if (!strcmp(argv[0], "reset"))
		return bt_cmd(reset, sizeof(reset));
	if (!strcmp(argv[0], "version"))
		return bt_cmd(version, sizeof(version));
	if (!strcmp(argv[0], "addr"))
		return bt_cmd(addr, sizeof(addr));
	if (!strcmp(argv[0], "raw") && argc > 1)
		return bt_cmd(raw, unhex(argv[1], raw, sizeof(raw)));
	return fprintf(stderr, "bt: unknown command\n"), 2;
}

/* ---- Wi-Fi: sprdwl command, type 2 subtype 0 ---- */

static int wifi_cmd(unsigned id, const uint8_t *pl, size_t n)
{
	uint8_t msg[128];
	struct want w = { .type = PT_WIFI, .sub = 0 };
	uint16_t len = 12 + n;
	int r;

	memset(msg, 0, 12);
	msg[0] = 0x10;			/* type 0 (command), sync, mode 0 */
	msg[1] = id;
	memcpy(msg + 2, &len, 2);
	if (n)
		memcpy(msg + 12, pl, n);
	r = wake();
	if (r)
		return printf("wifi: chip does not wake\n"), r;
	r = pk_send(PT_WIFI, 0, msg, len);
	if (r < 0)
		return printf("wifi: send: %s\n", strerror(-r)), r;
	r = wait_pkt(&w, 3000);
	if (r < 0)
		return printf("wifi cmd %u: no answer in 3 s\n", id), r;
	hexdump("wifi answer", w.out, w.len);
	return 0;
}

static int cmd_wifi(int argc, char **argv)
{
	if (argc < 1 || strcmp(argv[0], "info"))
		return fprintf(stderr, "wifi info\n"), 2;
	return wifi_cmd(1, NULL, 0);	/* WIFI_CMD_GET_INFO: model, version, capabilities */
}

/* ---- the first test ---- */

static void cmd_probe(const char *fw, const char *cal)
{
	struct wcn_info i;
	uint8_t pl[2] = { 0, 1 }, resp[32];
	uint32_t id = 0;
	size_t rn = 0;
	int ok;

	printf("== 1. driver state\n");
	cmd_info();
	if (ioctl(fd, WCN_IOC_INFO, &i) < 0)
		die("info");
	printf("== 2. is the firmware answering? (chip id through direct transfer)\n");
	ok = rd32(REG_CHIP_ID, &id) == 0;
	printf("chip id read: %s %08x\n", ok ? "ok" : "FAILED", id);
	if (!ok) {
		uint32_t v = WCN_POWER_CYCLE;

		printf("== 2a. chip powered off: power cycling\n");
		if (ioctl(fd, WCN_IOC_POWER, &v) < 0)
			die("power cycle");
		ok = rd32(REG_CHIP_ID, &id) == 0;
		printf("chip id after power cycle: %s %08x\n", ok ? "ok" : "FAILED", id);
	}
	if (!i.cpu_running) {
		const char *use_fw = fw ? fw : chip_fw_path();

		if (use_fw) {
			printf("== 2b. firmware not started by the kernel: loading %s\n", use_fw);
			cmd_load(use_fw, 1);
			sleep(1);
		}
	}
	printf("== 3. handshake (calibration block, chip ready)\n");
	if (handshake(cal, "/tmp/wcn-cali-result.bin")) {
		printf("handshake failed: stop here and send this output\n");
		return;
	}
	printf("== 4. bluetooth: HCI reset, local version\n");
	bt_cmd((const uint8_t[]){ 1, 0x03, 0x0c, 0 }, 4);
	bt_cmd((const uint8_t[]){ 1, 0x01, 0x10, 0 }, 4);
	printf("== 5. fm: open, close\n");
	if (fm_cmd(0, pl, 2, resp, &rn) == 0)
		fm_cmd(18, (const uint8_t[]){ 0 }, 1, resp, &rn);
	printf("== 6. wifi: get info\n");
	wifi_cmd(1, NULL, 0);
	printf("== done\n");
}

#ifndef WCN_LIB
/*
 * While wcnd (the Wi-Fi daemon) owns the chip it reads every packet: fm and
 * bt commands are run by it. Returns -1 when no wcnd answers.
 */
#include <sys/socket.h>
#include <sys/un.h>
static int via_wcnd(int argc, char **argv)
{
	struct sockaddr_un a = { .sun_family = AF_UNIX };
	char line[512];
	size_t n = 0;
	ssize_t r;
	int s, i, rc = 0;

	strcpy(a.sun_path, "/run/wcnd.sock");
	s = socket(AF_UNIX, SOCK_STREAM, 0);
	if (s < 0 || connect(s, (struct sockaddr *)&a, sizeof(a)) < 0) {
		if (s >= 0)
			close(s);
		return -1;
	}
	n = snprintf(line, sizeof(line), "wcnctl");
	for (i = 0; i < argc && n < sizeof(line) - 2; i++)
		n += snprintf(line + n, sizeof(line) - n, " %s", argv[i]);
	line[n++] = '\n';
	if (write(s, line, n) != (ssize_t)n)
		rc = 1;
	{
		/* the last line is "wcnctl-rc N": the exit code of the command */
		static char out[16384];
		size_t got = 0;
		char *t;

		while (got < sizeof(out) - 1 && (r = read(s, out + got, sizeof(out) - 1 - got)) > 0)
			got += r;
		out[got] = 0;
		t = strstr(out, "wcnctl-rc ");
		if (t) {
			rc = atoi(t + 10);
			*t = 0;
		}
		fputs(out, stdout);
	}
	close(s);
	return rc;
}

int main(int argc, char **argv)
{
	const char *dev = "/dev/wcn", *cal = NULL, *save = NULL, *fw = fw_path;
	int c;

	while ((c = getopt(argc, argv, "+vd:c:s:f:")) != -1) {
		switch (c) {
		case 'v': verbose = 1; break;
		case 'd': dev = optarg; break;
		case 'c': cal = optarg; break;
		case 's': save = optarg; break;
		case 'f': fw = optarg; break;
		default: return 2;
		}
	}
	if (optind >= argc) {
		fprintf(stderr, "usage: wcnctl [-v] [-d dev] [-c cal] [-f fw] probe|info|pin|irq|load|hold|run|power|"
				"handshake|peek|poke|r0|w0|r1|w1|rx|fm|bt|wifi ...\n");
		return 2;
	}
	argc -= optind;
	argv += optind;
	if (!strcmp(argv[0], "fm") || !strcmp(argv[0], "bt")) {
		int r = via_wcnd(argc, argv);

		if (r >= 0)
			return r;
	}
	if (!cal && access("/sdcard/.weaveros/wcn/wcn-cal.bin", R_OK) == 0)
		cal = "/sdcard/.weaveros/wcn/wcn-cal.bin";
	fw_path = fw;
	cal_path = cal;
	fd = open(dev, O_RDWR);
	if (fd < 0)
		die(dev);
	{
		struct wcn_info i;

		if (ioctl(fd, WCN_IOC_INFO, &i) == 0 && i.version)
			kver = i.version;
	}

	if (!strcmp(argv[0], "probe")) {
		cmd_probe(access(fw, R_OK) == 0 ? fw : NULL, cal);
	} else if (!strcmp(argv[0], "info") || !strcmp(argv[0], "pin")) {
		cmd_info();
	} else if (!strcmp(argv[0], "irq")) {
		cmd_irq(argc > 1 ? num(argv[1]) : 5000);
	} else if (!strcmp(argv[0], "load") && argc > 1) {
		cmd_load(argv[1], argc > 2 && !strcmp(argv[2], "run"));
	} else if (!strcmp(argv[0], "hold") || !strcmp(argv[0], "run")) {
		uint32_t v = argv[0][0] == 'r';

		if (ioctl(fd, WCN_IOC_CPU, &v) < 0)
			die("cpu");
	} else if (!strcmp(argv[0], "power") && argc > 1) {
		uint32_t v = !strcmp(argv[1], "cycle");

		if (ioctl(fd, WCN_IOC_POWER, &v) < 0)
			die("power");
		cmd_info();
	} else if (!strcmp(argv[0], "handshake")) {
		return handshake(cal, save) ? 1 : 0;
	} else if (!strcmp(argv[0], "peek") && argc > 1) {
		unsigned n = argc > 2 ? num(argv[2]) : 4, i;
		uint8_t *b = malloc(n);

		need(dt(num(argv[1]), b, n, 0), "peek");
		if (n == 4)
			printf("0x%08lx = %08x\n", num(argv[1]), *(uint32_t *)b);
		else
			for (i = 0; i < n; i += 16)
				hexdump("", b + i, n - i < 16 ? n - i : 16);
	} else if (!strcmp(argv[0], "dump") && argc > 3) {
		/* chip memory to a file, e.g. to compare RAM with wcn.bin (is the CPU running?) */
		size_t n = num(argv[2]);
		uint8_t *b = malloc(n);
		FILE *f = fopen(argv[3], "wb");

		if (!b || !f)
			die("dump");
		need(dt_big(num(argv[1]), b, n, 0), "dump");
		if (fwrite(b, 1, n, f) != n)
			die(argv[3]);
		fclose(f);
	} else if (!strcmp(argv[0], "poke") && argc > 2) {
		need(wr32(num(argv[1]), num(argv[2])), "poke");
	} else if ((argv[0][0] == 'r' || argv[0][0] == 'w') && (argv[0][1] == '0' || argv[0][1] == '1') &&
		   !argv[0][2] && argc > 1) {
		int f = argv[0][1] - '0', r;

		if (argv[0][0] == 'r') {
			r = c52(f, num(argv[1]), 0, 0);
			need(r, "cmd52");
			printf("f%d[0x%lx] = 0x%02x\n", f, num(argv[1]), r);
		} else {
			need(c52(f, num(argv[1]), 1, argc > 2 ? num(argv[2]) : 0), "cmd52");
		}
	} else if (!strcmp(argv[0], "rx")) {
		cmd_rx(argc > 1 ? num(argv[1]) : 0);
	} else if (!strcmp(argv[0], "up")) {
		int r = chip_up();

		printf(r ? "chip not up: %s\n" : "chip up%s\n", r ? strerror(-r) : "");
		return r ? 1 : 0;
	} else if (!strcmp(argv[0], "fm")) {
		return cmd_fm(argc - 1, argv + 1);
	} else if (!strcmp(argv[0], "bt")) {
		return cmd_bt(argc - 1, argv + 1);
	} else if (!strcmp(argv[0], "wifi")) {
		return cmd_wifi(argc - 1, argv + 1);
	} else {
		fprintf(stderr, "wcnctl: unknown command '%s'\n", argv[0]);
		return 2;
	}
	return 0;
}
#endif /* WCN_LIB */
