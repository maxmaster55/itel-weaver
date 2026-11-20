// SPDX-License-Identifier: GPL-2.0-only
/*
 * gsmdspd: remote control of the GSM DSP (/dev/gsmdsp) and of physical
 * memory for bring-up from the PC, over the USB network link.
 *
 * The driver puts the DSP back into reset when /dev/gsmdsp is closed, so a
 * one-shot tool cannot keep it running between steps; this daemon holds the
 * device open and takes one command per line:
 *
 *   PC:    nc 192.168.7.2 4729          (or: gsmdspd -i on the phone's shell)
 *
 * Every command answers with zero or more lines and then "ok" or "err ...".
 * Numbers are hex with or without 0x, or decimal with a leading '#'.
 *
 *   help                          this list
 *   open | close                  open /dev/gsmdsp (close resets the DSP)
 *   state                         ioctl STATUS
 *   stop                          ioctl STOP (reset held)
 *   load PATH                     firmware file -> image area (DSP stopped)
 *   loadtcp PORT                  same, from one TCP connection (no RAM copy)
 *   start [WAIT_MS [ENTRY]]       ioctl START
 *   command NUMBER P0 P1 P2 P3    queue command (then kick separately)
 *   kick                          ioctl KICK
 *   frame W0 W1 ... W17           queue one 36-byte instruction (u16 words)
 *   events [MAX [TIMEOUT_MS]]     read DSP events (default 32, 100 ms)
 *   rd ram|dp OFF LEN             hex dump of DSP RAM / dual-port area
 *   rd32 ram|dp OFF [N]           N 32-bit words
 *   wr8|wr16|wr32 ram|dp OFF VAL  store
 *   wrbytes ram|dp OFF HEXSTRING  store bytes
 *   fill ram|dp OFF LEN BYTE      memset
 *   watch ram|dp OFF LEN MS N     dump N times, MS apart (watch indices move)
 *   prd32 PHYS [N]                physical read via /dev/mem (32-bit)
 *   pwr32 PHYS VAL                physical write via /dev/mem (32-bit)
 *   psave PHYS LEN PORT           stream physical memory to one TCP client
 *   ramsave OFF LEN PORT          stream DSP RAM (mmap) to one TCP client
 *
 * The ADI window (0x40600000..0x4060ffff, the PMIC bus) and the modem GPTA
 * block (0xe0020000..0xe0020fff) are refused for
 * prd32/pwr32: a plain read there froze the phone once (docs/handoff.md).
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#include "../../kernel/drivers/itel/ums9117-gsmdsp.h"

#define PORT_DEFAULT	4729
#define ADI_LO		0x40600000u
#define ADI_HI		0x40610000u
#define GPTA_LO		0xe0020000u	/* modem GPTA / frame counter: froze the phone 2026-11-14 */
#define GPTA_HI		0xe0021000u

static int dev = -1;
static uint8_t *ram, *dpmap;	/* dpmap: page base; the area starts at +0xc00 */
static size_t dpmap_len;
static FILE *out;

static void say(const char *fmt, ...)
{
	va_list ap;

	va_start(ap, fmt);
	vfprintf(out, fmt, ap);
	va_end(ap);
	fputc('\n', out);
}

static int err(const char *fmt, ...)
{
	va_list ap;

	fputs("err ", out);
	va_start(ap, fmt);
	vfprintf(out, fmt, ap);
	va_end(ap);
	fputc('\n', out);
	return -1;
}

static int num(const char *s, unsigned long long *v)
{
	char *e;

	if (!s)
		return -1;
	if (*s == '#')
		*v = strtoull(s + 1, &e, 10);
	else
		*v = strtoull(s, &e, 16);
	return (*e || e == s) ? -1 : 0;
}

static void unmap_all(void)
{
	if (ram)
		munmap(ram, GSMDSP_RAM_SIZE);
	if (dpmap)
		munmap(dpmap, dpmap_len);
	ram = dpmap = NULL;
}

static int dev_open(void)
{
	if (dev >= 0)
		return 0;
	dev = open("/dev/gsmdsp", O_RDWR);
	if (dev < 0)
		return err("open /dev/gsmdsp: %s", strerror(errno));
	ram = mmap(NULL, GSMDSP_RAM_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, dev, 0);
	if (ram == MAP_FAILED) {
		ram = NULL;
		say("# mmap ram: %s", strerror(errno));
	}
	dpmap_len = ((GSMDSP_DP_BASE & 0xfff) + GSMDSP_DP_SIZE + 0xfff) & ~0xfffu;
	dpmap = mmap(NULL, dpmap_len, PROT_READ | PROT_WRITE, MAP_SHARED, dev, GSMDSP_MMAP_DP);
	if (dpmap == MAP_FAILED) {
		dpmap = NULL;
		say("# mmap dp: %s", strerror(errno));
	}
	return 0;
}

static void dev_close(void)
{
	unmap_all();
	if (dev >= 0)
		close(dev);
	dev = -1;
}

/* region name -> pointer and size */
static int region(const char *name, volatile uint8_t **p, size_t *size)
{
	if (dev_open())
		return -1;
	if (name && !strcmp(name, "ram") && ram) {
		*p = ram;
		*size = GSMDSP_RAM_SIZE;
		return 0;
	}
	if (name && !strcmp(name, "dp") && dpmap) {
		*p = dpmap + (GSMDSP_DP_BASE & 0xfff);
		*size = GSMDSP_DP_SIZE;
		return 0;
	}
	return err("region must be ram or dp (and mapped)");
}

static int range(const char *rn, const char *so, const char *sl, volatile uint8_t **p,
		 unsigned long long *off, unsigned long long *len)
{
	size_t size = 0;

	if (region(rn, p, &size))
		return -1;
	if (num(so, off) || num(sl, len))
		return err("bad number");
	if (*off > size || *len > size - *off)
		return err("out of range (size %#zx)", size);
	return 0;
}

static void hexdump(volatile uint8_t *p, unsigned long long base, size_t len)
{
	char line[100];
	size_t i, j;

	for (i = 0; i < len; i += 16) {
		int n = snprintf(line, sizeof(line), "%08llx:", base + i);

		for (j = i; j < i + 16 && j < len; j++)
			n += snprintf(line + n, sizeof(line) - n, " %02x", p[j]);
		say("%s", line);
	}
}

static int st_cmd(void)
{
	struct gsmdsp_status s;

	if (dev_open())
		return -1;
	if (ioctl(dev, GSMDSP_IOC_STATUS, &s))
		return err("STATUS: %s", strerror(errno));
	say("running %u image_bytes %u ready %u", s.running, s.image_bytes, s.ready);
	say("reset %#x vector %#x boot_enable %#x pmu_power %#x pmu_sleep %#x",
	    s.reset_reg, s.boot_vector, s.boot_enable, s.pmu_power, s.pmu_sleep);
	say("mbox from_dsp %u other %u sent %u busy %u", s.mbox_from_dsp, s.mbox_other,
	    s.mbox_sent, s.mbox_busy);
	say("resp read %u lost %u frames written %u refused %u", s.resp_read, s.resp_lost,
	    s.frames_written, s.frames_refused);
	if (dpmap) {
		volatile uint8_t *d = dpmap + (GSMDSP_DP_BASE & 0xfff);

		say("dp frameinst out %u in %u respq out %u in %u",
		    *(volatile uint16_t *)(d + 0x3a8), *(volatile uint16_t *)(d + 0x3aa),
		    *(volatile uint16_t *)(d + 0x7d0), *(volatile uint16_t *)(d + 0x7d2));
	}
	return 0;
}

static int load_fd(int fd)
{
	char buf[16384];
	off_t pos = 0;
	ssize_t n;

	if (dev_open())
		return -1;
	while ((n = read(fd, buf, sizeof(buf))) > 0) {
		if (pos + n > (off_t)GSMDSP_IMAGE_MAX)
			return err("image larger than %#x", GSMDSP_IMAGE_MAX);
		if (pwrite(dev, buf, n, pos) != n)
			return err("pwrite at %#llx: %s (stop first?)", (long long)pos,
				   strerror(errno));
		pos += n;
	}
	if (n < 0)
		return err("read: %s", strerror(errno));
	say("loaded %lld bytes", (long long)pos);
	return 0;
}

/* Listen on the USB cable link only (usb0): this port has no password, and the
 * phone may also be online over mobile data or a remote tunnel. */
static void usb_only(int s)
{
	if (s >= 0)
		setsockopt(s, SOL_SOCKET, SO_BINDTODEVICE, "usb0", 5);
}

static int listen_once(unsigned port)
{
	struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port) };
	int one = 1, s, c;

	s = socket(AF_INET, SOCK_STREAM, 0);
	if (s < 0)
		return err("socket: %s", strerror(errno));
	setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
	usb_only(s);
	if (bind(s, (struct sockaddr *)&a, sizeof(a)) || listen(s, 1)) {
		close(s);
		return err("bind %u: %s", port, strerror(errno));
	}
	say("# waiting on port %u", port);
	fflush(out);
	c = accept(s, NULL, NULL);
	close(s);
	if (c < 0)
		return err("accept: %s", strerror(errno));
	return c;
}

static int stream_out(volatile uint8_t *p, size_t len, unsigned port)
{
	int c = listen_once(port);
	size_t done = 0;
	uint8_t buf[4096];

	if (c < 0)
		return -1;
	while (done < len) {
		size_t n = len - done < sizeof(buf) ? len - done : sizeof(buf), i;
		ssize_t w;

		for (i = 0; i < n; i++)		/* byte copy: device memory */
			buf[i] = p[done + i];
		w = write(c, buf, n);
		if (w <= 0)
			break;
		done += w;
	}
	close(c);
	say("sent %zu bytes", done);
	return 0;
}

static int devmem_map(unsigned long long phys, size_t len, int wr, volatile uint8_t **p,
		      void **base, size_t *maplen)
{
	unsigned long long pg = phys & ~0xfffull;
	int fd;

	if (phys < ADI_HI && phys + len > ADI_LO)
		return err("ADI window %#x..%#x refused (froze the phone once)", ADI_LO, ADI_HI);
	if (phys < GPTA_HI && phys + len > GPTA_LO)
		return err("modem GPTA %#x..%#x refused (froze the phone once)", GPTA_LO, GPTA_HI);
	fd = open("/dev/mem", (wr ? O_RDWR : O_RDONLY) | O_SYNC);
	if (fd < 0)
		return err("/dev/mem: %s", strerror(errno));
	*maplen = ((phys - pg) + len + 0xfff) & ~0xfffull;
	*base = mmap(NULL, *maplen, wr ? PROT_READ | PROT_WRITE : PROT_READ, MAP_SHARED, fd, pg);
	close(fd);
	if (*base == MAP_FAILED)
		return err("mmap /dev/mem %#llx: %s", pg, strerror(errno));
	*p = (volatile uint8_t *)*base + (phys - pg);
	return 0;
}

static int events_cmd(unsigned long long max, unsigned long long tmo)
{
	struct gsmdsp_event ev[32];
	unsigned long long got = 0;
	struct pollfd pf;

	if (dev_open())
		return -1;
	pf.fd = dev;
	pf.events = POLLIN;
	while (got < max) {
		ssize_t n, i;

		if (poll(&pf, 1, (int)tmo) <= 0)
			break;
		n = read(dev, ev, sizeof(ev));
		if (n < 0)
			return err("read: %s", strerror(errno));
		for (i = 0; i < n / (ssize_t)sizeof(ev[0]) && got < max; i++, got++)
			say("ev %s t=%llu.%06llu w0=%08x p=%04x %04x %04x %04x",
			    ev[i].type == 1 ? "resp" : ev[i].type == 2 ? "mbox" : "?",
			    (unsigned long long)(ev[i].time_ns / 1000000000ull),
			    (unsigned long long)(ev[i].time_ns / 1000 % 1000000ull), ev[i].word0,
			    ev[i].param[0], ev[i].param[1], ev[i].param[2], ev[i].param[3]);
	}
	say("events %llu", got);
	return 0;
}

static int run(char *line)
{
	char *a[41];
	int n = 0;
	unsigned long long v1, v2, v3, v4, v5;
	volatile uint8_t *p;

	for (char *t = strtok(line, " \t\r\n"); t && n < 40; t = strtok(NULL, " \t\r\n"))
		a[n++] = t;
	if (!n)
		return 0;
	a[n] = NULL;
#define IS(s) (!strcmp(a[0], s))
	if (IS("help")) {
		say("open close state stop load loadtcp start kick command frame events rd rd32 wr8 wr16 "
		    "wr32 wrbytes fill watch prd32 pwr32 psave ramsave quit");
		return 0;
	}
	if (IS("open"))
		return dev_open();
	if (IS("close")) {
		dev_close();
		return 0;
	}
	if (IS("state"))
		return st_cmd();
	if (IS("stop")) {
		if (dev_open())
			return -1;
		return ioctl(dev, GSMDSP_IOC_STOP) ? err("STOP: %s", strerror(errno)) : 0;
	}
	if (IS("load")) {
		int fd = n > 1 ? open(a[1], O_RDONLY) : -1, r;

		if (fd < 0)
			return err("open %s: %s", n > 1 ? a[1] : "?", strerror(errno));
		r = load_fd(fd);
		close(fd);
		return r;
	}
	if (IS("loadtcp")) {
		int c, r;

		if (num(a[1], &v1))
			return err("loadtcp PORT");
		c = listen_once((unsigned)v1);
		if (c < 0)
			return -1;
		r = load_fd(c);
		close(c);
		return r;
	}
	if (IS("start")) {
		struct gsmdsp_start s = { .wait_ms = 200 };

		if (n > 1 && num(a[1], &v1) == 0)
			s.wait_ms = (uint32_t)v1;
		if (n > 2 && num(a[2], &v2) == 0)
			s.entry = (uint32_t)v2;
		if (dev_open())
			return -1;
		if (ioctl(dev, GSMDSP_IOC_START, &s))
			return err("START: %s (ready %u after %u ms)", strerror(errno), s.ready,
				   s.waited_ms);
		say("ready %u after %u ms", s.ready, s.waited_ms);
		return 0;
	}
	if (IS("kick")) {
		if (dev_open())
			return -1;
		return ioctl(dev, GSMDSP_IOC_KICK) ? err("KICK: %s", strerror(errno)) : 0;
	}
	if (IS("command")) {
		struct gsmdsp_command c;

		if (n != 6 || num(a[1], &v1) || v1 > UINT32_MAX)
			return err("command NUMBER P0 P1 P2 P3 (then kick)");
		c.number = (uint32_t)v1;
		for (int i = 0; i < 4; i++) {
			if (num(a[i + 2], &v1) || v1 > UINT16_MAX)
				return err("command parameter must fit u16");
			c.param[i] = (uint16_t)v1;
		}
		if (dev_open())
			return -1;
		return ioctl(dev, GSMDSP_IOC_COMMAND, &c) ?
			err("COMMAND: %s", strerror(errno)) : 0;
	}
	if (IS("frame")) {
		struct gsmdsp_frames f = { .count = 1 };
		int i;

		for (i = 1; i < n && i <= GSMDSP_FRAMEINST_SIZE / 2; i++) {
			if (num(a[i], &v1))
				return err("bad word %s", a[i]);
			f.inst[0].w[i - 1] = (uint16_t)v1;
		}
		if (dev_open())
			return -1;
		if (ioctl(dev, GSMDSP_IOC_FRAMES, &f))
			return err("FRAMES: %s", strerror(errno));
		say("written %u", f.written);
		return 0;
	}
	if (IS("events")) {
		v1 = 32;
		v2 = 100;
		if (n > 1)
			num(a[1], &v1);
		if (n > 2)
			num(a[2], &v2);
		return events_cmd(v1, v2);
	}
	if (IS("rd")) {
		if (range(a[1], a[2], a[3], &p, &v1, &v2))
			return -1;
		hexdump(p + v1, v1, v2);
		return 0;
	}
	if (IS("rd32")) {
		v3 = 1;
		if (n > 3 && num(a[3], &v3))
			return err("bad count");
		char cnt[24];

		snprintf(cnt, sizeof(cnt), "%llx", v3 * 4);
		if (range(a[1], a[2], cnt, &p, &v1, &v2))
			return -1;
		for (unsigned long long i = 0; i < v3; i++)
			say("%08llx: %08x", v1 + i * 4, *(volatile uint32_t *)(p + v1 + i * 4));
		return 0;
	}
	if (IS("wr8") || IS("wr16") || IS("wr32")) {
		int w = IS("wr8") ? 1 : IS("wr16") ? 2 : 4;
		char ws[4];

		snprintf(ws, sizeof(ws), "%x", w);
		if (range(a[1], a[2], ws, &p, &v1, &v2) || num(a[3], &v3))
			return err("wrN ram|dp OFF VAL");
		if (w == 1)
			p[v1] = (uint8_t)v3;
		else if (w == 2)
			*(volatile uint16_t *)(p + v1) = (uint16_t)v3;
		else
			*(volatile uint32_t *)(p + v1) = (uint32_t)v3;
		return 0;
	}
	if (IS("wrbytes")) {
		size_t len = n > 3 ? strlen(a[3]) / 2 : 0;
		char ls[24];

		snprintf(ls, sizeof(ls), "%zx", len);
		if (!len || range(a[1], a[2], ls, &p, &v1, &v2))
			return err("wrbytes ram|dp OFF HEX");
		for (size_t i = 0; i < len; i++) {
			unsigned int b;

			if (sscanf(a[3] + 2 * i, "%2x", &b) != 1)
				return err("bad hex");
			p[v1 + i] = (uint8_t)b;
		}
		return 0;
	}
	if (IS("fill")) {
		if (range(a[1], a[2], a[3], &p, &v1, &v2) || num(a[4], &v3))
			return err("fill ram|dp OFF LEN BYTE");
		for (unsigned long long i = 0; i < v2; i++)
			p[v1 + i] = (uint8_t)v3;
		return 0;
	}
	if (IS("watch")) {
		if (range(a[1], a[2], a[3], &p, &v1, &v2) || num(a[4], &v4) || num(a[5], &v5))
			return err("watch ram|dp OFF LEN MS N");
		for (unsigned long long k = 0; k < v5; k++) {
			struct timespec ts;

			clock_gettime(CLOCK_MONOTONIC, &ts);
			say("# t=%ld.%06ld", (long)ts.tv_sec, ts.tv_nsec / 1000);
			hexdump(p + v1, v1, v2);
			fflush(out);
			usleep((useconds_t)v4 * 1000);
		}
		return 0;
	}
	if (IS("prd32") || IS("pwr32")) {
		int wr = IS("pwr32");
		void *base;
		size_t ml;

		v2 = 1;
		if (num(a[1], &v1) || (n > 2 && num(a[2], &v2)) || (v1 & 3))
			return err("%s PHYS(aligned) %s", a[0], wr ? "VAL" : "[N]");
		if (devmem_map(v1, wr ? 4 : v2 * 4, wr, &p, &base, &ml))
			return -1;
		if (wr)
			*(volatile uint32_t *)p = (uint32_t)v2;
		else
			for (unsigned long long i = 0; i < v2; i++)
				say("%08llx: %08x", v1 + i * 4, ((volatile uint32_t *)p)[i]);
		munmap(base, ml);
		return 0;
	}
	if (IS("psave")) {
		void *base;
		size_t ml;
		int r;

		if (num(a[1], &v1) || num(a[2], &v2) || num(a[3], &v3))
			return err("psave PHYS LEN PORT");
		if (devmem_map(v1, v2, 0, &p, &base, &ml))
			return -1;
		r = stream_out(p, v2, (unsigned)v3);
		munmap(base, ml);
		return r;
	}
	if (IS("ramsave")) {
		if (num(a[3], &v3) || range("ram", a[1], a[2], &p, &v1, &v2))
			return err("ramsave OFF LEN PORT");
		return stream_out(p + v1, v2, (unsigned)v3);
	}
	return err("unknown command %s (try help)", a[0]);
}

static void session(FILE *in, FILE *o)
{
	char line[1024];

	out = o;
	say("gsmdspd ready (help for commands)");
	fflush(out);
	while (fgets(line, sizeof(line), in)) {
		if (!strncmp(line, "quit", 4))
			break;
		if (run(line) == 0)
			say("ok");
		fflush(out);
	}
}

int main(int argc, char **argv)
{
	struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(PORT_DEFAULT) };
	int one = 1, s;

	signal(SIGPIPE, SIG_IGN);
	if (argc > 1 && !strcmp(argv[1], "-i")) {
		session(stdin, stdout);
		return 0;
	}
	if (argc > 2 && !strcmp(argv[1], "-p"))
		a.sin_port = htons((uint16_t)atoi(argv[2]));
	s = socket(AF_INET, SOCK_STREAM, 0);
	setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
	usb_only(s);
	if (s < 0 || bind(s, (struct sockaddr *)&a, sizeof(a)) || listen(s, 1)) {
		perror("gsmdspd");
		return 1;
	}
	/* one client at a time; the device (and the running DSP) stays open between them */
	for (;;) {
		int c = accept(s, NULL, NULL);
		FILE *in, *o;

		if (c < 0)
			continue;
		in = fdopen(c, "r");
		o = fdopen(dup(c), "w");
		if (in && o)
			session(in, o);
		if (in)
			fclose(in);
		if (o)
			fclose(o);
	}
}
