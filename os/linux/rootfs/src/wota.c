// SPDX-License-Identifier: GPL-2.0-only
/*
 * wota: WeaverOS over-the-air update of the phone's own UserImg, through
 * /dev/userimg (kernel: os/linux/kernel/drivers/itel/ums9117-nand.c,
 * docs/62-nand-ota.md).
 *
 *   wota info                 chip id, stock format record, bad-block map,
 *                             whether writes are built/allowed, counters
 *   wota read OUT             the whole partition (0x1180000 bytes) to OUT,
 *                             prints its sha256
 *   wota verify IMAGE         compare the partition with IMAGE byte for byte
 *                             (IMAGE: the user-linux.bin that was flashed)
 *   wota page BLOCK PAGE [raw]   one physical page: ECC result, spare, data
 *   wota rawdump FIRST LAST OUT  physical blocks FIRST..LAST, ECC off, main +
 *                             spare (2112 bytes per page) to OUT, for the PC
 *   wota write IMAGE SHA256   OTA: only in a kernel built with the write
 *                             option and with allow_write=1. Checks the
 *                             file's sha256 and shape (DHTB v1, payload fits,
 *                             0xff after it, 0x1180000 bytes), rewrites only
 *                             the blocks that differ (erase, program, the
 *                             driver reads every page back), then compares
 *                             the whole partition with the file again.
 *
 * Numbers take 0x for hex. -d DEV (default /dev/userimg).
 */
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

#include "../../kernel/drivers/itel/ums9117-nand-uapi.h"

static const char *dev = "/dev/userimg";

/* ---- sha256 (FIPS 180-4) ---- */
struct sha256 {
	uint32_t h[8];
	uint64_t len;
	uint8_t buf[64];
	unsigned int n;
};

static const uint32_t K[64] = {
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
	0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
	0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
	0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
	0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
	0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
	0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
};

#define ROR(x, n) (((x) >> (n)) | ((x) << (32 - (n))))

static void sha_block(struct sha256 *s, const uint8_t *p)
{
	uint32_t w[64], a, b, c, d, e, f, g, h, t1, t2;
	int i;

	for (i = 0; i < 16; i++)
		w[i] = (uint32_t)p[4 * i] << 24 | p[4 * i + 1] << 16 | p[4 * i + 2] << 8 | p[4 * i + 3];
	for (i = 16; i < 64; i++) {
		uint32_t s0 = ROR(w[i - 15], 7) ^ ROR(w[i - 15], 18) ^ (w[i - 15] >> 3);
		uint32_t s1 = ROR(w[i - 2], 17) ^ ROR(w[i - 2], 19) ^ (w[i - 2] >> 10);

		w[i] = w[i - 16] + s0 + w[i - 7] + s1;
	}
	a = s->h[0]; b = s->h[1]; c = s->h[2]; d = s->h[3];
	e = s->h[4]; f = s->h[5]; g = s->h[6]; h = s->h[7];
	for (i = 0; i < 64; i++) {
		t1 = h + (ROR(e, 6) ^ ROR(e, 11) ^ ROR(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i];
		t2 = (ROR(a, 2) ^ ROR(a, 13) ^ ROR(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
		h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
	}
	s->h[0] += a; s->h[1] += b; s->h[2] += c; s->h[3] += d;
	s->h[4] += e; s->h[5] += f; s->h[6] += g; s->h[7] += h;
}

static void sha_init(struct sha256 *s)
{
	static const uint32_t iv[8] = { 0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
					0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19 };

	memcpy(s->h, iv, sizeof(iv));
	s->len = 0;
	s->n = 0;
}

static void sha_add(struct sha256 *s, const void *data, size_t len)
{
	const uint8_t *p = data;

	s->len += len;
	while (len) {
		size_t k = 64 - s->n < len ? 64 - s->n : len;

		memcpy(s->buf + s->n, p, k);
		s->n += k;
		p += k;
		len -= k;
		if (s->n == 64) {
			sha_block(s, s->buf);
			s->n = 0;
		}
	}
}

static void sha_hex(struct sha256 *s, char out[65])
{
	uint64_t bits = s->len * 8;
	uint8_t pad = 0x80, z = 0, l[8];
	int i;

	sha_add(s, &pad, 1);
	while (s->n != 56)
		sha_add(s, &z, 1);
	for (i = 0; i < 8; i++)
		l[i] = bits >> (56 - 8 * i);
	sha_add(s, l, 8);
	for (i = 0; i < 8; i++)
		sprintf(out + 8 * i, "%08x", s->h[i]);
}

/* ---- helpers ---- */
static void die(const char *what)
{
	fprintf(stderr, "wota: %s: %s\n", what, strerror(errno));
	exit(1);
}

static unsigned long num(const char *s)
{
	char *e;
	unsigned long v = strtoul(s, &e, 0);

	if (!*s || *e) {
		fprintf(stderr, "wota: bad number %s\n", s);
		exit(2);
	}
	return v;
}

static int open_dev(void)
{
	int fd = open(dev, O_RDONLY);

	if (fd < 0)
		die(dev);
	return fd;
}

static struct un_info info;

static void get_info(int fd)
{
	if (ioctl(fd, UN_IOC_INFO, &info))
		die("UN_IOC_INFO");
}

/*
 * Everything streams one 128 KiB block at a time: the phone has 64 MB and a
 * RAM disk, two whole images (35 MB) would not fit.
 */
static uint8_t pbuf[UN_BLOCK_BYTES], fbuf[UN_BLOCK_BYTES];

/* UserImg block b (0..139) from the partition */
static int read_block(int fd, unsigned int b, uint8_t *buf)
{
	size_t done = 0;
	off_t off = (off_t)b * UN_BLOCK_BYTES;

	while (done < UN_BLOCK_BYTES) {
		ssize_t n = pread(fd, buf + done, UN_BLOCK_BYTES - done, off + done);

		if (n <= 0) {
			fprintf(stderr, "\nwota: read UserImg block %u (physical %#x) page %zu: %s\n",
				b, UN_UI_START_BLOCK + b, done / UN_PAGE_BYTES,
				n ? strerror(errno) : "end of device");
			return -1;
		}
		done += n;
	}
	if (b % 8 == 7 || b == UN_UI_NBLOCKS - 1)
		fprintf(stderr, "  %u/%d blocks\r", b + 1, UN_UI_NBLOCKS);
	return 0;
}

struct image {
	FILE *f;
	long len;
};

static void open_image(const char *path, struct image *im)
{
	im->f = fopen(path, "rb");
	if (!im->f)
		die(path);
	fseek(im->f, 0, SEEK_END);
	im->len = ftell(im->f);
	if (im->len <= 0 || im->len > UN_UI_BYTES) {
		fprintf(stderr, "wota: %s: size %ld, partition holds %d\n", path, im->len, UN_UI_BYTES);
		exit(1);
	}
}

/* block b of the file, 0xff past its end */
static void image_block(struct image *im, unsigned int b, uint8_t *buf)
{
	long off = (long)b * UN_BLOCK_BYTES, n = 0;

	memset(buf, 0xff, UN_BLOCK_BYTES);
	if (off < im->len) {
		n = im->len - off < UN_BLOCK_BYTES ? im->len - off : UN_BLOCK_BYTES;
		if (fseek(im->f, off, SEEK_SET) || fread(buf, 1, n, im->f) != (size_t)n)
			die("image read");
	}
}

/* ---- commands ---- */
static int cmd_info(void)
{
	int fd = open_dev();
	unsigned int i;

	get_info(fd);
	printf("chip       id %02x %02x (%s), %u blocks of 128 KiB\n", info.mid, info.did,
	       info.chip_known ? "in the stock table" : "UNKNOWN", info.blocks);
	printf("features   a0=%02x (protection) b0=%02x (config) c0=%02x (status)\n",
	       info.feat_a0, info.feat_b0, info.feat_c0);
	if (info.boot_block < 0) {
		printf("VBM_BOOT   not found\n");
	} else {
		printf("VBM_BOOT   block %#x page %u, version %u, %u boot blocks, %u partitions\n",
		       info.boot_block, info.boot_page, info.version, info.boot_num, info.nparts);
		printf("UserImg    id 4: %#x..%#x attr %#x -> %s\n", info.ui_start, info.ui_end,
		       info.ui_attr, info.layout_ok ? "as expected (0x160..0x1eb, 0x100)" : "UNEXPECTED");
		printf("bad blocks map %#x/%#x, sn %u, %u replaced, %u touch UserImg\n",
		       info.map0, info.map1, info.map_sn, info.nremap, info.ui_remapped);
		for (i = 0; i < info.nremap && i < UN_MAX_REMAP; i++)
			printf("           %#x -> %#x\n", info.remap[i][0], info.remap[i][1]);
	}
	printf("write      %s\n", !info.write_built ? "not built (read-only kernel)" :
	       info.write_allowed ? "ALLOWED" : "built, not allowed (allow_write=0 or checks failed)");
	printf("counters   %llu pages read, sectors: %llu refresh, %llu erased, %llu uncorrectable;"
	       " %llu programmed, %llu erased blocks; last result %d\n",
	       (unsigned long long)info.pages_read, (unsigned long long)info.sect_refresh,
	       (unsigned long long)info.sect_erased, (unsigned long long)info.sect_uncorr,
	       (unsigned long long)info.pages_programmed, (unsigned long long)info.blocks_erased,
	       info.last_rc);
	close(fd);
	return info.chip_known && info.layout_ok ? 0 : 1;
}

static void print_counters(int fd)
{
	if (ioctl(fd, UN_IOC_INFO, &info))
		return;
	printf("sectors: %llu refresh, %llu erased, %llu uncorrectable\n",
	       (unsigned long long)info.sect_refresh, (unsigned long long)info.sect_erased,
	       (unsigned long long)info.sect_uncorr);
}

static int cmd_read(const char *out)
{
	int fd = open_dev();
	struct sha256 s;
	char hex[65];
	unsigned int b;
	FILE *f = fopen(out, "wb");

	if (!f)
		die(out);
	sha_init(&s);
	for (b = 0; b < UN_UI_NBLOCKS; b++) {
		if (read_block(fd, b, pbuf))
			return 1;
		sha_add(&s, pbuf, UN_BLOCK_BYTES);
		if (fwrite(pbuf, 1, UN_BLOCK_BYTES, f) != UN_BLOCK_BYTES)
			die(out);
	}
	if (fclose(f))
		die(out);
	fprintf(stderr, "\n");
	sha_hex(&s, hex);
	printf("partition sha256 %s (%#x bytes to %s)\n", hex, UN_UI_BYTES, out);
	print_counters(fd);
	return 0;
}

/* partition against image: 0 equal, >0 differing blocks, -1 read error */
static int compare(int fd, struct image *im, int quiet)
{
	struct sha256 sp, sf;
	char hp[65], hf[65];
	unsigned int b, nbad = 0;
	size_t ndiff = 0, first = 0, i;

	sha_init(&sp);
	sha_init(&sf);
	for (b = 0; b < UN_UI_NBLOCKS; b++) {
		if (read_block(fd, b, pbuf))
			return -1;
		image_block(im, b, fbuf);
		sha_add(&sp, pbuf, UN_BLOCK_BYTES);
		sha_add(&sf, fbuf, UN_BLOCK_BYTES);
		if (!memcmp(pbuf, fbuf, UN_BLOCK_BYTES))
			continue;
		for (i = 0; i < UN_BLOCK_BYTES; i++)
			if (pbuf[i] != fbuf[i]) {
				if (!ndiff)
					first = (size_t)b * UN_BLOCK_BYTES + i;
				ndiff++;
			}
		if (nbad < 16 && !quiet)
			fprintf(stderr, "\n  differs: UserImg block %u (physical %#x)", b,
				UN_UI_START_BLOCK + b);
		nbad++;
	}
	fprintf(stderr, "\n");
	sha_hex(&sp, hp);
	sha_hex(&sf, hf);
	printf("partition sha256 %s\n", hp);
	printf("file      sha256 %s (padded to %#x with 0xff)\n", hf, UN_UI_BYTES);
	if (!ndiff) {
		printf("MATCH: all %#x bytes equal\n", UN_UI_BYTES);
		return 0;
	}
	printf("DIFFERENT: %zu bytes in %u blocks, first at %#zx\n", ndiff, nbad, first);
	return nbad;
}

static int cmd_verify(const char *path)
{
	int fd = open_dev();
	struct image im;
	int rc;

	open_image(path, &im);
	rc = compare(fd, &im, 0);
	print_counters(fd);
	return rc ? 1 : 0;
}

static void hexdump(const uint8_t *p, size_t n)
{
	size_t i;

	for (i = 0; i < n; i++)
		printf("%02x%s", p[i], (i % 32 == 31 || i == n - 1) ? "\n" : " ");
}

static int rawpage(int fd, unsigned int blk, unsigned int pg, int ecc, uint8_t *m, uint8_t *s,
		   struct un_rawpage *r)
{
	memset(r, 0, sizeof(*r));
	r->main = (uintptr_t)m;
	r->spare = (uintptr_t)s;
	r->block = blk;
	r->page = pg;
	r->ecc = ecc;
	return ioctl(fd, UN_IOC_RAWPAGE, r);
}

static int cmd_page(unsigned int blk, unsigned int pg, int ecc)
{
	int fd = open_dev();
	uint8_t m[UN_PAGE_BYTES], s[UN_SPARE_BYTES];
	struct un_rawpage r;

	if (rawpage(fd, blk, pg, ecc, m, s, &r))
		die("UN_IOC_RAWPAGE");
	printf("block %#x page %u (%s): result %d, ECC status %04x %04x, verdict %u %u\n",
	       blk, pg, ecc ? "ECC" : "raw", r.rc, r.st[0], r.st[1], r.verdict[0], r.verdict[1]);
	printf("spare:\n");
	hexdump(s, UN_SPARE_BYTES);
	printf("main (first 256 bytes):\n");
	hexdump(m, 256);
	return r.rc ? 1 : 0;
}

static int cmd_rawdump(unsigned int first, unsigned int last, const char *out)
{
	int fd = open_dev();
	uint8_t m[UN_PAGE_BYTES], s[UN_SPARE_BYTES];
	struct un_rawpage r;
	unsigned int b, p, fails = 0;
	FILE *f = fopen(out, "wb");

	if (!f)
		die(out);
	if (last < first)
		return 2;
	for (b = first; b <= last; b++) {
		for (p = 0; p < UN_PAGES_PER_BLOCK; p++) {
			if (rawpage(fd, b, p, 0, m, s, &r))
				die("UN_IOC_RAWPAGE");
			if (r.rc)
				fails++;
			if (fwrite(m, 1, sizeof(m), f) != sizeof(m) || fwrite(s, 1, sizeof(s), f) != sizeof(s))
				die(out);
		}
		fprintf(stderr, "  block %#x\r", b);
	}
	if (fclose(f))
		die(out);
	fprintf(stderr, "\n");
	printf("%u pages (2112 bytes each, ECC off) to %s, %u controller errors\n",
	       (last - first + 1) * UN_PAGES_PER_BLOCK, out, fails);
	return fails ? 1 : 0;
}

/* the shape src/re/userimg_image.py check wants, and the sha256 */
static int image_ok(struct image *im, const char *want_sha)
{
	const uint8_t *h = fbuf;
	uint32_t ver, size;
	struct sha256 s;
	char hex[65];
	unsigned int b;
	size_t i;

	if (im->len != UN_UI_BYTES)
		return fprintf(stderr, "wota: image is %#lx bytes, must be %#x\n", im->len, UN_UI_BYTES), 0;
	image_block(im, 0, fbuf);
	ver = h[4] | h[5] << 8 | h[6] << 16 | (uint32_t)h[7] << 24;
	size = h[0x30] | h[0x31] << 8 | h[0x32] << 16 | (uint32_t)h[0x33] << 24;
	if (memcmp(h, "DHTB", 4) || ver != 1)
		return fprintf(stderr, "wota: not a DHTB v1 image\n"), 0;
	for (i = 8; i < 0x200; i++)
		if (h[i] && !(i >= 0x30 && i < 0x34))
			return fprintf(stderr, "wota: DHTB header byte %#zx not zero\n", i), 0;
	if (size == 0 || 0x200 + (size_t)size > UN_UI_BYTES)
		return fprintf(stderr, "wota: payload size %#x does not fit\n", size), 0;
	sha_init(&s);
	for (b = 0; b < UN_UI_NBLOCKS; b++) {
		size_t base = (size_t)b * UN_BLOCK_BYTES;

		image_block(im, b, fbuf);
		sha_add(&s, fbuf, UN_BLOCK_BYTES);
		for (i = 0; i < UN_BLOCK_BYTES; i++)
			if (base + i >= 0x200 + (size_t)size && fbuf[i] != 0xff)
				return fprintf(stderr, "wota: byte %#zx after the payload is not 0xff\n",
					       base + i), 0;
	}
	sha_hex(&s, hex);
	if (strcmp(hex, want_sha))
		return fprintf(stderr, "wota: image sha256 %s, expected %s: refused\n", hex, want_sha), 0;
	printf("image: DHTB v1, payload %#x bytes, sha256 ok\n", size);
	return 1;
}

static int cmd_write(const char *path, const char *want_sha)
{
	int fd = open_dev();
	struct image im;
	unsigned int b, p, todo = 0, done = 0;

	open_image(path, &im);
	if (!image_ok(&im, want_sha))
		return 1;
	get_info(fd);
	if (!info.write_allowed) {
		fprintf(stderr, "wota: writes not allowed (%s); see wota info\n",
			info.write_built ? "allow_write=0 or a layout check failed" :
			"read-only kernel");
		return 1;
	}
	/* read the whole partition once first: it must read cleanly */
	for (b = 0; b < UN_UI_NBLOCKS; b++) {
		if (read_block(fd, b, pbuf)) {
			fprintf(stderr, "wota: the partition does not read cleanly: refused\n");
			return 1;
		}
		image_block(&im, b, fbuf);
		todo += !!memcmp(pbuf, fbuf, UN_BLOCK_BYTES);
	}
	printf("\n%u of %u blocks differ\n", todo, UN_UI_NBLOCKS);
	for (b = 0; b < UN_UI_NBLOCKS; b++) {
		struct un_erase e = { .ui_block = b };

		if (read_block(fd, b, pbuf))
			return 1;
		image_block(&im, b, fbuf);
		if (!memcmp(pbuf, fbuf, UN_BLOCK_BYTES))
			continue;
		printf("  [%u/%u] block %u (physical %#x): erase", ++done, todo, b,
		       UN_UI_START_BLOCK + b);
		fflush(stdout);
		if (ioctl(fd, UN_IOC_ERASE, &e)) {
			printf(" FAILED (status %#x): %s\n", e.status, strerror(errno));
			return 1;
		}
		printf(", program");
		fflush(stdout);
		for (p = 0; p < UN_PAGES_PER_BLOCK; p++) {
			struct un_program pr = {
				.main = (uintptr_t)(fbuf + p * UN_PAGE_BYTES),
				.ui_block = b, .page = p,
			};

			if (ioctl(fd, UN_IOC_PROGRAM, &pr)) {
				printf(" FAILED at page %u: %s\n", p, strerror(errno));
				return 1;
			}
		}
		printf(", read back ok\n");
	}
	printf("final check of the whole partition:\n");
	return compare(fd, &im, 0) ? 1 : 0;
}

static void usage(void)
{
	fprintf(stderr,
		"usage: wota [-d DEV] info | read OUT | verify IMAGE | page BLOCK PAGE [raw]\n"
		"            | rawdump FIRST LAST OUT | write IMAGE SHA256\n");
	exit(2);
}

int main(int argc, char **argv)
{
	int a = 1;

	if (argc > 2 && !strcmp(argv[1], "-d")) {
		dev = argv[2];
		a = 3;
	}
	if (a >= argc)
		usage();
	argv += a;
	argc -= a;
	if (!strcmp(argv[0], "info"))
		return cmd_info();
	if (!strcmp(argv[0], "read") && argc == 2)
		return cmd_read(argv[1]);
	if (!strcmp(argv[0], "verify") && argc == 2)
		return cmd_verify(argv[1]);
	if (!strcmp(argv[0], "page") && (argc == 3 || argc == 4))
		return cmd_page(num(argv[1]), num(argv[2]), !(argc == 4 && !strcmp(argv[3], "raw")));
	if (!strcmp(argv[0], "rawdump") && argc == 4)
		return cmd_rawdump(num(argv[1]), num(argv[2]), argv[3]);
	if (!strcmp(argv[0], "write") && argc == 3)
		return cmd_write(argv[1], argv[2]);
	usage();
	return 2;
}
