// SPDX-License-Identifier: GPL-2.0-only
/*
 * mocord: run stock MOCOR code inside the phone's Linux, at stock's own
 * addresses (docs/47, milestone M1). Single-threaded, no ThreadX yet: it calls
 * stock functions one by one, with a handful of OS functions replaced.
 *
 *   mocord [--fake FILE] [-d DIR] CMD...
 *     DIR   holds code.bin rw.bin iram.bin nv.bin hooks.txt (src/re/mocord_prep.py);
 *           default /sdcard/.weaveros/mocord
 *     CMD   call:ADDR[:ARG...]   call a stock function (Thumb), print r0
 *           set:ADDR:VAL         32-bit write in the process (stock RAM)
 *           get:ADDR             32-bit read in the process
 *           pw:PHYS:VAL          32-bit physical write through /dev/mem
 *           pr:PHYS              32-bit physical read through /dev/mem
 *           isr:LINE             run the handler stock registered for LINE once
 *           load:FILE:ADDR       copy a file into the process at ADDR
 *           trace:1 | trace:0    print every register access of later calls
 *                                (I/O below 0xC0000000 is then emulated too)
 *           dump:ADDR:LEN:FILE   write process memory (DSP RAM, on-chip RAM) to a file
 *           sleep:MS             wait
 *           timeout:SECONDS      abort later calls that run longer (default 5)
 *     --fake FILE  use a sparse file as "physical memory" instead of /dev/mem
 *                  (PC test under qemu-arm; nothing reaches hardware)
 *
 * Memory (virtual = physical where hardware or the DSPs can see it):
 *   0x00000000..0x00002000  not mappable on ARM Linux: stock's on-chip RAM code
 *                           (iram.bin) lives at IRAM_ALIAS; jumps redirected,
 *                           data accesses emulated
 *   0x00002000..0x00020000  /dev/mem: on-chip RAM (DSP dual-port queues)
 *   0x80000000..0x80E65000  /dev/mem: DSP RAMs, CM4 code, stock buffers
 *   0x80E65000..            private: code.bin (stock image, copy-on-write)
 *   0x81A92000..0x826B7000  private: RW data (rw.bin at 0x81C20000) and BSS
 *   0x83FE0000..0x84000000  private: zeroed (stock scatter record)
 *   0x84100000..0x84900000  private: pool for stock's OSA allocations
 *   other I/O below 0xC0000000: mapped page by page on first touch
 *   I/O at 0xC0000000 and up (modem blocks): each access is emulated in the
 *   SIGSEGV handler through a /dev/mem alias (Linux user space ends there).
 * Hazards (docs/46): never call stock code that reads 0xE0020000, 0xE0101000
 * or 0xD15Exxxx before the radio power-on 0x8106469a has run in this boot.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define PG 0x1000u
#define CODE_VA 0x80E65000u
#define RW_VA 0x81C20000u
#define DATA_LO 0x81A92000u
#define DATA_HI 0x826B7000u
#define IRAM_ALIAS 0x8F000000u	/* stock's code for on-chip RAM 0..0x2000 (ARM Linux
				 * cannot map the first two pages): jumps there are
				 * redirected here, data accesses emulated against it */

static int memfd = -1;
static const char *dir = "/sdcard/.weaveros/mocord";
static sigjmp_buf abort_call;
static volatile int in_call;
static unsigned long emulated, mapped_pages;

static void die(const char *fmt, ...)
{
	va_list ap;

	va_start(ap, fmt);
	vfprintf(stderr, fmt, ap);
	va_end(ap);
	fputc('\n', stderr);
	exit(1);
}

static void *map_fixed(uint32_t va, uint32_t len, int prot, int flags, int fd, off_t off)
{
	void *p = mmap((void *)va, len, prot, flags | MAP_FIXED, fd, off);

	if (p == MAP_FAILED)
		die("mmap %#x+%#x: %s", va, len, strerror(errno));
	return p;
}

static void load_file(const char *name, uint32_t va, uint32_t max)
{
	char path[512];
	struct stat st;
	int fd;

	snprintf(path, sizeof(path), "%s/%s", dir, name);
	fd = open(path, O_RDONLY);
	if (fd < 0 || fstat(fd, &st))
		die("%s: %s", path, strerror(errno));
	if ((uint32_t)st.st_size > max)
		die("%s: too big", path);
	for (off_t done = 0; done < st.st_size;) {
		ssize_t n = pread(fd, (char *)va + done, st.st_size - done, done);

		if (n <= 0)
			die("%s: read failed", path);
		done += n;
	}
	close(fd);
}

/* ---- physical memory (/dev/mem or the fake file) ---- */

static volatile void *phys_alias(uint32_t pa)
{
	static struct { uint32_t page; char *va; } cache[128];
	static unsigned next;
	uint32_t page = pa & ~(PG - 1);

	for (unsigned i = 0; i < 128; i++)
		if (cache[i].va && cache[i].page == page)
			return cache[i].va + (pa & (PG - 1));
	char *va = mmap(NULL, PG, PROT_READ | PROT_WRITE, MAP_SHARED, memfd, (off_t)page);

	if (va == MAP_FAILED)
		die("alias %#x: %s", pa, strerror(errno));
	if (cache[next].va)
		munmap(cache[next].va, PG);
	cache[next].page = page;
	cache[next].va = va;
	next = (next + 1) % 128;
	return va + (pa & (PG - 1));
}

static uint32_t prd(uint32_t pa, int size)
{
	volatile void *p = phys_alias(pa);

	return size == 1 ? *(volatile uint8_t *)p : size == 2 ? *(volatile uint16_t *)p
							       : *(volatile uint32_t *)p;
}

static void pwr(uint32_t pa, uint32_t v, int size)
{
	volatile void *p = phys_alias(pa);

	if (size == 1)
		*(volatile uint8_t *)p = v;
	else if (size == 2)
		*(volatile uint16_t *)p = v;
	else
		*(volatile uint32_t *)p = v;
}

/* ---- fault handling: page-in low I/O, emulate high I/O, skip CP15 ---- */

static unsigned long *reg(mcontext_t *mc, int n)
{
	return &mc->arm_r0 + n;		/* r0..r10, fp, ip, sp, lr, pc are contiguous */
}

static void it_advance(mcontext_t *mc)
{
	uint32_t cpsr = mc->arm_cpsr;
	uint32_t it = ((cpsr >> 8) & 0xFC) | ((cpsr >> 25) & 3);

	if (!it)
		return;
	it = (it & 7) == 0 ? 0 : (it & 0xE0) | ((it << 1) & 0x1F);
	cpsr &= ~((0x3Fu << 10) | (3u << 25));
	cpsr |= ((it >> 2) & 0x3F) << 10 | (it & 3) << 25;
	mc->arm_cpsr = cpsr;
}

static uint32_t low_rd(uint32_t a, int size)
{
	volatile uint8_t *p = (volatile uint8_t *)(IRAM_ALIAS + a);

	return size == 1 ? *p : size == 2 ? *(volatile uint16_t *)p : *(volatile uint32_t *)p;
}

static void low_wr(uint32_t a, uint32_t v, int size)
{
	volatile uint8_t *p = (volatile uint8_t *)(IRAM_ALIAS + a);

	if (size == 1)
		*p = v;
	else if (size == 2)
		*(volatile uint16_t *)p = v;
	else
		*(volatile uint32_t *)p = v;
}

static uint32_t last_pa, last_size, last_load, last_stock_pc, last_stock_lr;	/* for fault reports */
static int tracing;			/* trace:1: every I/O access is emulated and printed */
static uint32_t io_pages[512];
static unsigned n_io_pages;

static void access_reg(mcontext_t *mc, int load, int size, int sign, int rt, uint32_t a)
{
	last_pa = a; last_size = size; last_load = load; last_stock_pc = mc->arm_pc; last_stock_lr = mc->arm_lr;
	if (a < 0x2000) {
		if (load)
			*reg(mc, rt) = low_rd(a, size);
		else
			low_wr(a, *reg(mc, rt), size);
		return;
	}
	if (load) {
		uint32_t v = prd(a, size);

		if (tracing)
			printf("  %08lx R%d %#x -> %#x\n", mc->arm_pc & ~1ul, size * 8, a, v);
		if (sign && size == 1)
			v = (int8_t)v;
		if (sign && size == 2)
			v = (int16_t)v;
		*reg(mc, rt) = v;
	} else {
		uint32_t v = *reg(mc, rt);

		if (size < 4)
			v &= (1u << (size * 8)) - 1;
		if (tracing)
			printf("  %08lx W%d %#x = %#x\n", mc->arm_pc & ~1ul, size * 8, a, v);
		pwr(a, v, size);
	}
}

static int multi(mcontext_t *mc, int load, int rn, uint32_t list, int db, int wb)
{
	int n = __builtin_popcount(list);
	uint32_t a = *reg(mc, rn) - (db ? 4 * n : 0);

	for (int r = 0; r < 16; r++)
		if (list & (1u << r)) {
			access_reg(mc, load, 4, 0, r, a);
			a += 4;
		}
	if (wb)
		*reg(mc, rn) += db ? -4 * n : 4 * n;
	return 0;
}

/* ARM-state load/store (stock has ARM-mode code too, e.g. 0x81949664). */
static int emulate_arm(mcontext_t *mc, uint32_t fa)
{
	uint32_t in = *(uint32_t *)mc->arm_pc;
	int rn = (in >> 16) & 15, rt = (in >> 12) & 15, load = (in >> 20) & 1;
	int p = (in >> 24) & 1, u = (in >> 23) & 1, w = (in >> 21) & 1;

	if ((in & 0x0E000000) == 0x08000000) {			/* LDM/STM */
		uint32_t list = in & 0xFFFF, base = *reg(mc, rn);
		int n = __builtin_popcount(list);
		uint32_t a = u ? base + (p ? 4 : 0) : base - 4 * n + (p ? 0 : 4);

		for (int r = 0; r < 16; r++)
			if (list & (1u << r)) {
				access_reg(mc, load, 4, 0, r, a);
				a += 4;
			}
		if (w && !(load && (list & (1u << rn))))
			*reg(mc, rn) = u ? base + 4 * n : base - 4 * n;
	} else if ((in & 0x0C000000) == 0x04000000) {		/* LDR/STR(B) */
		if ((w || !p) && (in & 0x02000000))
			return -1;				/* register offset + writeback */
		access_reg(mc, load, (in >> 22) & 1 ? 1 : 4, 0, rt, fa);
		if (w || !p)
			*reg(mc, rn) += u ? (in & 0xFFF) : -(in & 0xFFF);
	} else if ((in & 0x0E000090) == 0x00000090 && (in & 0x60)) {	/* halfword, dual */
		int sh = (in >> 5) & 3;
		uint32_t imm = (in & 0x00400000) ? ((in >> 4) & 0xF0) | (in & 0xF) : 0;

		if ((w || !p) && !(in & 0x00400000))
			return -1;
		if (!load && sh >= 2) {				/* LDRD (sh 2) / STRD (sh 3) */
			uint32_t a = fa;

			access_reg(mc, sh == 2, 4, 0, rt, a);
			access_reg(mc, sh == 2, 4, 0, rt + 1, a + 4);
		} else {
			access_reg(mc, load, sh == 1 ? 2 : sh == 2 ? 1 : 2, load && sh >= 2, rt, fa);
		}
		if (w || !p)
			*reg(mc, rn) += u ? imm : -imm;
	} else {
		return -1;
	}
	mc->arm_pc += 4;
	emulated++;
	return 0;
}

/* Emulate the Thumb load/store at pc against fault address @fa. 0 = done. */
static int emulate_ls(mcontext_t *mc, uint32_t fa)
{
	uint16_t h1 = *(uint16_t *)mc->arm_pc, h2 = *(uint16_t *)(mc->arm_pc + 2);
	int len = 2;

	if (!(mc->arm_cpsr & 0x20))
		return emulate_arm(mc, fa);
	if ((h1 & 0xF000) == 0x5000) {			/* reg offset */
		static const int sz[8] = { 4, 2, 1, 1, 4, 2, 1, 2 };
		static const int ld[8] = { 0, 0, 0, 1, 1, 1, 1, 1 };
		int op = (h1 >> 9) & 7;

		access_reg(mc, ld[op], sz[op], op == 3 || op == 7, h1 & 7, fa);
	} else if ((h1 & 0xE000) == 0x6000) {		/* word / byte imm5 */
		access_reg(mc, h1 & 0x800, h1 & 0x1000 ? 1 : 4, 0, h1 & 7, fa);
	} else if ((h1 & 0xF000) == 0x8000) {		/* half imm5 */
		access_reg(mc, h1 & 0x800, 2, 0, h1 & 7, fa);
	} else if ((h1 & 0xF000) == 0xC000) {		/* LDM/STM */
		int rn = (h1 >> 8) & 7, load = h1 & 0x800;

		multi(mc, load, rn, h1 & 0xFF, 0, !(load && (h1 & (1u << rn))));
	} else if ((h1 & 0xFE00) == 0xF800) {		/* 32-bit single */
		int size = 1 << ((h1 >> 5) & 3), load = h1 & 0x10, sign = h1 & 0x100;
		int rn = h1 & 15, rt = h2 >> 12;

		len = 4;
		if (size > 4)
			return -1;
		access_reg(mc, load, size, sign, rt, fa);
		if (!(h1 & 0x80) && (h2 & 0x800) && ((h2 & 0x100) || !(h2 & 0x400))) {
			int32_t imm = h2 & 0xFF;	/* imm8 with writeback */

			*reg(mc, rn) += (h2 & 0x200) ? imm : -imm;
		}
	} else if ((h1 & 0xFE40) == 0xE840) {		/* LDRD/STRD */
		int load = h1 & 0x10, rn = h1 & 15;
		int32_t imm = (h2 & 0xFF) * 4;
		uint32_t a = *reg(mc, rn), ad = (h1 & 0x100) ? a + ((h1 & 0x80) ? imm : -imm) : a;

		len = 4;
		access_reg(mc, load, 4, 0, h2 >> 12, ad);
		access_reg(mc, load, 4, 0, (h2 >> 8) & 15, ad + 4);
		if (h1 & 0x20)
			*reg(mc, rn) = a + ((h1 & 0x80) ? imm : -imm);
	} else if ((h1 & 0xFE40) == 0xE800 && ((h1 >> 7) & 3) % 3) {	/* LDM/STM.W */
		len = 4;
		multi(mc, h1 & 0x10, h1 & 15, h2, ((h1 >> 7) & 3) == 2, h1 & 0x20);
	} else {
		return -1;
	}
	mc->arm_pc += len;
	it_advance(mc);
	emulated++;
	return 0;
}

static void on_segv(int sig, siginfo_t *si, void *ctx)
{
	mcontext_t *mc = &((ucontext_t *)ctx)->uc_mcontext;
	uint32_t fa = (uint32_t)(uintptr_t)si->si_addr;

	(void)sig;
	if (fa < 0x2000 && (mc->arm_pc & ~1ul) == fa) {	/* a jump into on-chip RAM code */
		mc->arm_pc = IRAM_ALIAS + fa;
		return;
	}
	if (fa < 0x2000 || fa >= 0xC0000000u) {
		if (!emulate_ls(mc, fa))
			return;
	} else if (tracing && fa >= 0x20000000u && fa < 0x80000000u) {
		if (!emulate_ls(mc, fa))
			return;
	} else if (fa >= 0x20000000u && fa < 0x80000000u) {
		if (n_io_pages < 512)
			io_pages[n_io_pages++] = fa & ~(PG - 1);
		if (mmap((void *)(fa & ~(PG - 1)), PG, PROT_READ | PROT_WRITE,
			 MAP_SHARED | MAP_FIXED, memfd, (off_t)(fa & ~(PG - 1))) != MAP_FAILED) {
			mapped_pages++;
			return;
		}
	}
	fprintf(stderr, "!! signal %d, fault at %#x, pc %#lx (%04x %04x)\n", si->si_signo, fa,
		mc->arm_pc, *(uint16_t *)mc->arm_pc, *(uint16_t *)(mc->arm_pc + 2));
	if (mc->arm_pc >= 0x90000000u && mc->arm_pc < 0xA0000000u)
		fprintf(stderr, "   inside mocord, emulating stock pc %#x (lr %#x): %s of %u bytes at phys %#x\n",
			last_stock_pc, last_stock_lr, last_load ? "read" : "write", last_size, last_pa);
	if (in_call)
		siglongjmp(abort_call, 1);
	_exit(2);
}

static void on_ill(int sig, siginfo_t *si, void *ctx)
{
	mcontext_t *mc = &((ucontext_t *)ctx)->uc_mcontext;
	uint16_t h1 = *(uint16_t *)mc->arm_pc, h2 = *(uint16_t *)(mc->arm_pc + 2);

	(void)sig;
	(void)si;
	if ((mc->arm_cpsr & 0x20) && (h1 & 0xEF00) == 0xEE00 && ((h2 >> 8) & 15) == 15) {
		if ((h1 & 0x10) && (h2 >> 12) != 15)	/* MRC p15: reads as 0 */
			*reg(mc, h2 >> 12) = 0;
		mc->arm_pc += 4;
		it_advance(mc);
		return;
	}
	if ((mc->arm_cpsr & 0x20) && (h1 == 0xBF30 || h1 == 0xBF20)) {	/* WFI / WFE */
		mc->arm_pc += 2;
		it_advance(mc);
		return;
	}
	fprintf(stderr, "!! illegal instruction at %#lx (%04x %04x)\n", mc->arm_pc, h1, h2);
	if (in_call)
		siglongjmp(abort_call, 1);
	_exit(3);
}

/* a stock wait loop that never ends: say where it spins, abort the call */
static unsigned call_timeout = 5;

static void on_alarm(int sig, siginfo_t *si, void *uc_)
{
	ucontext_t *uc = uc_;

	(void)sig; (void)si;
	printf("!! call timed out after %u s at pc %#lx lr %#lx\n", call_timeout,
	       uc->uc_mcontext.arm_pc, uc->uc_mcontext.arm_lr);
	if (in_call)
		siglongjmp(abort_call, 1);
	_exit(5);
}

/* ---- the replaced stock OS functions ---- */

static int is_text(uint32_t p)
{
	return p >= CODE_VA && p < 0x81A91300u;
}

static const char *str(uint32_t p)
{
	return is_text(p) || (p >= DATA_LO && p < DATA_HI) ? (const char *)p : "?";
}

static uint32_t h_zero(void) { return 0; }
static uint32_t h_trace(void) { return 0; }

static uint32_t h_printf(uint32_t fmt)
{
	printf("  stock: %s\n", str(fmt));
	return 0;
}

static uint32_t h_sprintf(uint32_t buf)
{
	if (buf)
		*(char *)buf = 0;
	return 0;
}

static uint32_t h_sleep(uint32_t ms)
{
	usleep(ms * 1000);
	return 0;
}

static uint32_t h_assert(uint32_t a, uint32_t b, uint32_t c, uint32_t d)
{
	printf("!! stock assert: %s / %s / %#x / %#x\n", str(a), str(b), c, d);
	if (in_call)
		siglongjmp(abort_call, 1);
	exit(4);
}

/* stock's OSA heap (osa_threadx_mem_mgr.c) is set up by ThreadX start-up, which
 * mocord skips: allocations come from a bump pool instead, frees are ignored */
#define POOL_VA 0x84100000u
#define POOL_SIZE 0x00800000u
static uint32_t pool_next = POOL_VA;

static uint32_t h_alloc(uint32_t ent, uint32_t id, uint32_t type, uint32_t size)
{
	uint32_t p = (pool_next + 7) & ~7u;

	(void)ent; (void)id; (void)type;
	if (p + size > POOL_VA + POOL_SIZE) {
		printf("!! stock heap pool full (%#x bytes asked)\n", size);
		if (in_call)
			siglongjmp(abort_call, 1);
		exit(4);
	}
	pool_next = p + size;
	return p;
}

static uint32_t h_sci_alloc(uint32_t size)
{
	return h_alloc(0, 0, 0, size);
}

static uint32_t h_os_fatal(uint32_t msg, uint32_t a, uint32_t b, uint32_t file)
{
	printf("!! stock OSA fatal: %s / %s / %#x / %#x\n", str(msg), str(file), a, b);
	if (in_call)
		siglongjmp(abort_call, 1);
	exit(4);
}

static uint8_t *nv;
static size_t nv_len;

static const uint8_t *nv_item(uint32_t id, uint32_t *size)
{
	for (size_t o = 4; o + 4 <= nv_len;) {
		uint16_t i = nv[o] | nv[o + 1] << 8, n = nv[o + 2] | nv[o + 3] << 8;

		if (i == 0xFFFF || n == 0xFFFF)
			break;
		if (i == id) {
			*size = n;
			return nv + o + 4;
		}
		o += 4 + ((n + 3u) & ~3u);
	}
	return NULL;
}

static uint32_t h_nv_size(uint32_t id)
{
	uint32_t n = 0;

	nv_item(id, &n);
	printf("  NV size %#x -> %#x\n", id, n);
	return n;
}

static uint32_t h_nv_read(uint32_t id, uint32_t len, uint32_t dst)
{
	uint32_t n = 0;
	const uint8_t *p = nv_item(id, &n);

	printf("  NV read %#x (%#x bytes) -> %#x%s\n", id, len, dst, p ? "" : " MISSING");
	if (!p)
		return 1;
	memcpy((void *)dst, p, len < n ? len : n);
	return 0;
}

static struct { uint32_t irq, handler; } isrs[64];
static int n_isrs;

static uint32_t h_isr_reg(uint32_t irq, uint32_t handler, uint32_t c, uint32_t d)
{
	printf("  ISR register: line %u -> %#x (%#x %#x)\n", irq, handler, c, d);
	if (n_isrs < 64) {
		isrs[n_isrs].irq = irq;
		isrs[n_isrs].handler = handler;
		n_isrs++;
	}
	return 0;
}

static uint32_t h_irq_enable(uint32_t irq)
{
	printf("  IRQ enable %u\n", irq);
	return 0;
}

static uint32_t h_irq_disable(uint32_t irq)
{
	printf("  IRQ disable %u\n", irq);
	return 0;
}

static const struct { const char *name; void *fn; } impls[] = {
	{ "isr_reg", h_isr_reg }, { "irq_enable", h_irq_enable },
	{ "irq_disable", h_irq_disable },
	{ "zero", h_zero }, { "trace", h_trace }, { "printf", h_printf },
	{ "sprintf", h_sprintf }, { "sleep", h_sleep }, { "assert", h_assert },
	{ "irq_off", h_zero }, { "irq_restore", h_zero },
	{ "nv_size", h_nv_size }, { "nv_read", h_nv_read },
	{ "alloc", h_alloc }, { "sci_alloc", h_sci_alloc }, { "free", h_zero }, { "os_fatal", h_os_fatal },
};

/* Patch a Thumb function entry with "ldr.w pc, [pc, #k]" and the address. */
static void hook(uint32_t at, void *fn)
{
	uint16_t *p = (uint16_t *)at;
	uint32_t target = (uint32_t)(uintptr_t)fn;

	if (at & 2) {
		p[0] = 0xF8DF; p[1] = 0xF004; p[2] = 0xBF00;	/* literal at at + 6 */
		memcpy(p + 3, &target, 4);
	} else {
		p[0] = 0xF8DF; p[1] = 0xF000;			/* literal at at + 4 */
		memcpy(p + 2, &target, 4);
	}
	__builtin___clear_cache((char *)at, (char *)at + 12);
}

static void load_hooks(void)
{
	char path[512], name[64];
	unsigned addr, n = 0;
	FILE *f;

	snprintf(path, sizeof(path), "%s/hooks.txt", dir);
	f = fopen(path, "r");
	if (!f)
		die("%s: %s", path, strerror(errno));
	while (fscanf(f, "%x %63s", &addr, name) == 2) {
		size_t i;

		for (i = 0; i < sizeof(impls) / sizeof(impls[0]); i++)
			if (!strcmp(impls[i].name, name))
				break;
		if (i == sizeof(impls) / sizeof(impls[0]))
			die("hooks.txt: unknown %s", name);
		hook(addr, impls[i].fn);
		n++;
	}
	fclose(f);
	printf("%u stock functions replaced\n", n);
}

/* ---- set-up ---- */

static void setup(const char *fake)
{
	struct sigaction sa = { .sa_flags = SA_SIGINFO | SA_NODEFER };
	char path[512];
	struct stat st;
	int fd;

	if (fake) {
		memfd = open(fake, O_RDWR | O_CREAT, 0600);
		if (memfd < 0 || ftruncate(memfd, (off_t)1 << 32))
			die("%s: %s", fake, strerror(errno));
	} else {
		memfd = open("/dev/mem", O_RDWR | O_SYNC);
		if (memfd < 0)
			die("/dev/mem: %s", strerror(errno));
		fd = open("/proc/sys/vm/mmap_min_addr", O_WRONLY);
		if (fd >= 0) {
			if (write(fd, "0\n", 2) < 0)
				perror("mmap_min_addr");
			close(fd);
		}
	}

	map_fixed(IRAM_ALIAS, 0x2000, PROT_READ | PROT_WRITE | PROT_EXEC,
		  MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	load_file("iram.bin", IRAM_ALIAS, 0x2000);
	map_fixed(0x2000, 0x1E000, PROT_READ | PROT_WRITE, MAP_SHARED, memfd, 0x2000);
	map_fixed(0x80000000u, CODE_VA - 0x80000000u, PROT_READ | PROT_WRITE,
		  MAP_SHARED, memfd, (off_t)0x80000000u);

	snprintf(path, sizeof(path), "%s/code.bin", dir);
	fd = open(path, O_RDONLY);
	if (fd < 0 || fstat(fd, &st))
		die("%s: %s", path, strerror(errno));
	map_fixed(CODE_VA, (st.st_size + PG - 1) & ~(PG - 1), PROT_READ | PROT_WRITE | PROT_EXEC,
		  MAP_PRIVATE, fd, 0);
	close(fd);
	map_fixed(DATA_LO, DATA_HI - DATA_LO, PROT_READ | PROT_WRITE | PROT_EXEC,
		  MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
	load_file("rw.bin", RW_VA, 0x6F000);
	map_fixed(0x83FE0000u, 0x20000, PROT_READ | PROT_WRITE,
		  MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	map_fixed(POOL_VA, POOL_SIZE, PROT_READ | PROT_WRITE,
		  MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);

	snprintf(path, sizeof(path), "%s/nv.bin", dir);
	fd = open(path, O_RDONLY);
	if (fd < 0 || fstat(fd, &st))
		die("%s: %s", path, strerror(errno));
	nv_len = st.st_size;
	nv = malloc(nv_len);
	if (!nv || pread(fd, nv, nv_len, 0) != (ssize_t)nv_len)
		die("nv.bin: read failed");
	close(fd);

	sa.sa_sigaction = on_segv;
	sigaction(SIGSEGV, &sa, NULL);
	sigaction(SIGBUS, &sa, NULL);
	sa.sa_sigaction = on_ill;
	sigaction(SIGILL, &sa, NULL);
	sa.sa_sigaction = on_alarm;
	sigaction(SIGALRM, &sa, NULL);
	load_hooks();
}

static uint32_t num(const char *s)
{
	return (uint32_t)strtoul(s, NULL, 0);
}

static void run(char *cmd);

static void run(char *cmd)
{
	char *f[8];
	int n = 0;

	for (char *t = strtok(cmd, ":"); t && n < 8; t = strtok(NULL, ":"))
		f[n++] = t;
	if (n >= 2 && !strcmp(f[0], "call")) {
		uint32_t (*fn)(uint32_t, uint32_t, uint32_t, uint32_t) =
			(void *)(uintptr_t)(num(f[1]) | 1);
		uint32_t a[4] = { 0 };
		struct timespec t0, t1;

		for (int i = 2; i < n && i < 6; i++)
			a[i - 2] = num(f[i]);
		printf("> call %s\n", f[1]);
		fflush(stdout);
		emulated = mapped_pages = 0;
		clock_gettime(CLOCK_MONOTONIC, &t0);
		if (sigsetjmp(abort_call, 1)) {
			alarm(0);
			in_call = 0;
			printf("  aborted\n");
			return;
		}
		in_call = 1;
		alarm(call_timeout);
		uint32_t r = fn(a[0], a[1], a[2], a[3]);

		alarm(0);
		in_call = 0;
		clock_gettime(CLOCK_MONOTONIC, &t1);
		printf("  returns %#x (%.1f ms, %lu emulated accesses, %lu I/O pages mapped)\n", r,
		       (t1.tv_sec - t0.tv_sec) * 1e3 + (t1.tv_nsec - t0.tv_nsec) / 1e6,
		       emulated, mapped_pages);
	} else if (n >= 2 && !strcmp(f[0], "isr")) {	/* isr:LINE  run its handler once */
		for (int k = 0; k < n_isrs; k++)
			if (isrs[k].irq == num(f[1])) {
				char c[32];

				snprintf(c, sizeof(c), "call:%#x:%u", isrs[k].handler & ~1u, isrs[k].irq);
				run(c);
			}
	} else if (n == 3 && !strcmp(f[0], "load")) {	/* load:FILE:ADDR */
		int fd = open(f[1], O_RDONLY);
		struct stat st;

		if (fd < 0 || fstat(fd, &st))
			die("%s: %s", f[1], strerror(errno));
		for (off_t done = 0; done < st.st_size;) {
			ssize_t k = pread(fd, (char *)(uintptr_t)num(f[2]) + done,
					  st.st_size - done, done);

			if (k <= 0)
				die("%s: read failed", f[1]);
			done += k;
		}
		close(fd);
		printf("  loaded %s (%#llx bytes) at %#x\n", f[1], (long long)st.st_size, num(f[2]));
	} else if (n == 4 && !strcmp(f[0], "dump")) {	/* dump:ADDR:LEN:FILE */
		int fd = open(f[3], O_WRONLY | O_CREAT | O_TRUNC, 0644);
		uint32_t a = num(f[1]), len = num(f[2]);

		if (fd < 0 || write(fd, (void *)(uintptr_t)a, len) != (ssize_t)len)
			die("%s: %s", f[3], strerror(errno));
		close(fd);
		printf("  dumped %#x+%#x to %s\n", a, len, f[3]);
	} else if (n == 2 && !strcmp(f[0], "trace")) {	/* trace:1 | trace:0 */
		tracing = num(f[1]);
		if (tracing) {		/* unmap the I/O pages so every access traps */
			for (unsigned k = 0; k < n_io_pages; k++)
				munmap((void *)(uintptr_t)io_pages[k], PG);
			n_io_pages = 0;
		}
	} else if (n == 2 && !strcmp(f[0], "sleep")) {	/* sleep:MS */
		usleep(num(f[1]) * 1000);
		printf("  slept %u ms\n", num(f[1]));
	} else if (n == 2 && !strcmp(f[0], "timeout")) {	/* timeout:SECONDS */
		call_timeout = num(f[1]);
	} else if (n == 3 && !strcmp(f[0], "set")) {
		*(volatile uint32_t *)(uintptr_t)num(f[1]) = num(f[2]);
	} else if (n == 2 && !strcmp(f[0], "get")) {
		printf("  [%#x] = %#x\n", num(f[1]), *(volatile uint32_t *)(uintptr_t)num(f[1]));
	} else if (n == 3 && !strcmp(f[0], "pw")) {
		pwr(num(f[1]), num(f[2]), 4);
	} else if (n == 2 && !strcmp(f[0], "pr")) {
		printf("  phys %#x = %#x\n", num(f[1]), prd(num(f[1]), 4));
	} else {
		die("bad command %s", f[0]);
	}
	fflush(stdout);
}

int main(int argc, char **argv)
{
	const char *fake = NULL;
	int i = 1;

	setvbuf(stdout, NULL, _IOLBF, 0);
	for (; i < argc && argv[i][0] == '-'; i++) {
		if (!strcmp(argv[i], "--fake") && i + 1 < argc)
			fake = argv[++i];
		else if (!strcmp(argv[i], "-d") && i + 1 < argc)
			dir = argv[++i];
		else
			die("usage: mocord [--fake FILE] [-d DIR] call:ADDR[:ARG..] set:A:V get:A pw:P:V pr:P ...");
	}
	setup(fake);
	for (; i < argc; i++)
		run(argv[i]);
	return 0;
}
