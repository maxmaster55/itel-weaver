/* WeaverOS Linux loader for the itel IT9220 (UMS9117).
 *
 * Runs at 0x81000000 after the WeaverOS-only launcher has stopped the stock
 * kernel (docs/boot-flash-recovery.md). MMU and caches are off, so every access is uncached and
 * must be aligned (built with -mno-unaligned-access).
 *
 *  1. stop the PMIC and AP watchdogs (fpdoom sys_wdg_stop);
 *  2. set up the panel with WeaverOS's proven path (lcd_own.c) and show a
 *     boot screen, so a hang later is visible as "stuck at step N";
 *  3. measure which system timer runs: the Unisoc AP timer the stock kernel
 *     used, or the Cortex-A7 generic timer; pick that device tree and write
 *     the measured rate into it;
 *  4. copy zImage to 0x81c00000 and the tree to 0x82500000, wait for the
 *     last LCD frame, and jump to the zImage (r0 = 0, r1 = ~0, r2 = dtb).
 *
 * Linux (with os/linux/kernel's drivers) then uses RAM 0x81000000..0x83fe0000
 * only, the area the stock AP kernel owned.
 */
#include <stdint.h>
#include <stddef.h>
#include "font.h"	/* generated: font_8x16[256*16] from the kernel's lib/fonts */

#define MEM4(a) (*(volatile uint32_t *)(a))

#define ZIMAGE_ADDR 0x81c00000u
#define DTB_ADDR    0x82500000u
#define FB_ADDR     0x82580000u	/* loader's own screen; Linux reuses the RAM */
#define RAM_START   0x81000000u
#define RAM_END     0x83fe0000u
#define RATE_MARK   0xf7ee0001u

#define LCD_W 240
#define LCD_H 320

extern const uint8_t zimage_start[], zimage_end[];
extern const uint8_t dtb_sprd_start[], dtb_sprd_end[];
extern const uint8_t dtb_arch_start[], dtb_arch_end[];
extern uint8_t __bss_start[], __bss_end[];
extern void boot_linux(uint32_t zimage, uint32_t dtb) __attribute__((noreturn));
extern uint64_t read_cntpct(void);
extern uint32_t read_cntfrq(void);
extern uint32_t read_cpsr(void);
extern uint32_t read_midr(void);

void *memset(void *d, int c, size_t n)
{
	uint8_t *p = d;
	while (n--) *p++ = (uint8_t)c;
	return d;
}

void *memcpy(void *d, const void *s, size_t n)
{
	uint8_t *p = d;
	const uint8_t *q = s;
	while (n--) *p++ = *q++;
	return d;
}

static uint32_t ms(void) { return MEM4(0x4023000c); }	/* AP syst, 1 kHz */

static void wait_ms(uint32_t n)
{
	uint32_t t0 = ms();
	while (ms() - t0 < n) __asm__ volatile("");
}

static void spin(unsigned n) { do __asm__ volatile(""); while (--n); }

/* ---- ADI and watchdogs (fpdoom ums9117/syscode.c, STANDALONE) ---------- */

static uint32_t adi_read(uint32_t addr)
{
	int32_t a = 0;
	for (int tries = 0; tries < 5; tries++) {
		uint32_t t0;
		MEM4(0x40600028u) = addr;
		t0 = ms();
		while ((a = (int32_t)MEM4(0x4060002cu)) < 0)
			if (ms() - t0 > 5) break;
		if (a >= 0 && ((uint32_t)a >> 16 & 0x7fff) == (addr >> 2 & 0x7fff))
			return (uint16_t)a;
	}
	return a < 0 ? 0 : (uint16_t)a;
}

static void adi_write(uint32_t addr, uint32_t val)
{
	uint32_t t0 = ms();
	while (MEM4(0x40600030u) & 0x800)
		if (ms() - t0 > 10) break;
	MEM4(addr) = val;
}

static void wdg_stop(void)
{
	uint32_t wdg = 0x40608040u, ap = 0x40310000u, t0;

	adi_write(wdg + 0x20, 0xe551);			/* unlock */
	adi_write(wdg + 0, 0xffff);
	adi_write(wdg + 4, 0xffff);
	adi_write(wdg + 8, adi_read(wdg + 8) & ~0xbu);	/* stop, no reset */
	adi_write(wdg + 0x20, ~0xe551u);		/* lock */

	MEM4(ap + 0x20) = 0xe551;
	MEM4(ap + 0x00) = 0xffff;
	MEM4(ap + 0x04) = 0xffff;
	t0 = ms();
	while (MEM4(ap + 0x10) & 0x10)
		if (ms() - t0 > 5) break;
	MEM4(ap + 0x08) &= ~0xfu;
	MEM4(ap + 0x20) = 0x1aae;
}

/* ---- LCD (os/userimg/src/lcd_own.c, without the hosted parts) ---------- */

#define AHB_CR(x) MEM4(0x20e00000u + (x))
#define APB_CR(x) MEM4(0x402e0000u + (x))
#define SPI_BASE 0x70b00000u
#define LCDC_BASE 0x20800000u
#define PANEL_RESET 0x402e160cu
#define LCD_HZ 48000000u
#define SPI_CLK 192000000u
#define LCD_MARKER 0x00010203u	/* the Linux driver looks for this */

typedef volatile struct {
	uint32_t txd, clkd, ctl0, ctl1, ctl2, ctl3, ctl4, ctl5;
	uint32_t int_en, int_clr, int_raw, int_mask, sts1, sts2, dspwait, sts3;
	uint32_t ctl6, sts4, fifo_rst, ctl7, sts5, ctl8, ctl9, ctl10;
	uint32_t ctl11, ctl12, sts6, sts7, sts8, sts9;
} spi_t;

typedef volatile struct {
	uint32_t ctrl, disp_size, lcm_start, lcm_size;
	uint32_t bg_color, fifo_status, sync_delay, dummy0;
	struct { uint32_t ctrl, y_base_addr, uv_base_addr, size_xy, pitch, disp_xy, dummy[6]; } img;
	struct { uint32_t ctrl, base_addr, alpha_base_addr, size_xy, pitch, disp_xy, alpha, grey_rgb, ck, dummy[3]; } ocd1, ocd2, ocd3;
	struct { uint32_t ctrl, base_addr, start_xy, size_xy, pitch, dummy[3]; } cap;
	struct { uint32_t ctrl, contrast, saturation, brightness; } y2r;
	struct { uint32_t en, clr, status, raw; } irq;
} lcdc_t;
_Static_assert(offsetof(lcdc_t, cap) == 0xe0, "lcdc cap");
_Static_assert(offsetof(lcdc_t, irq) == 0x110, "lcdc irq");
_Static_assert(offsetof(spi_t, ctl12) == 0x64, "spi ctl12");

#define SPI ((spi_t *)SPI_BASE)
#define LCDC ((lcdc_t *)LCDC_BASE)

static unsigned lcd_timeouts;
#define WAIT(cond) do { uint32_t t0_ = ms(); \
	while (cond) if (ms() - t0_ > 100) { lcd_timeouts++; break; } } while (0)

static void spi_set_chnl_len(unsigned v) { SPI->ctl0 = (SPI->ctl0 & ~(0x1fu << 2)) | (v & 0x1fu) << 2; }
static void spi_set_mode(unsigned v) { SPI->ctl7 = (SPI->ctl7 & ~(7u << 3)) | v << 3; }
static void spi_set_cd(unsigned d) { SPI->ctl8 = (SPI->ctl8 & ~(1u << 15)) | d << 15; }

static void spi_set_tx_len(unsigned len, unsigned dummy)
{
	uint32_t a = SPI->ctl8 & ~0x3ffu, b = SPI->ctl9 & ~0xffffu;
	SPI->ctl8 = a | dummy << 4 | len >> 16;
	SPI->ctl9 = b | (len & 0xffffu);
}

static void spi_wait_tx(void)
{
	WAIT(!(SPI->int_raw & 1u << 8));
	SPI->int_clr |= 1u << 8;
	WAIT(SPI->sts2 & 1u << 8);
	WAIT(!(SPI->sts2 & 1u << 7));
}

static void spi_send(unsigned idx, unsigned v)
{
	if (!idx) spi_set_cd(0);
	spi_set_tx_len(1, 0);
	SPI->ctl12 |= 2u;
	SPI->txd = v;
	spi_wait_tx();
	if (!idx) spi_set_cd(1);
}

static void spi_init(void)
{
	unsigned clkd;
	APB_CR(0x1134) = 0x200;
	MEM4(0x21500054u) = 3;
	spin(100);
	MEM4(0x71301004u) = 0x40;
	spin(1000);
	MEM4(0x71302004u) = 0x40;
	spin(1000);
	SPI->int_en = 0;
	SPI->ctl0 = 0xf00u | 2u | 8u << 2;
	SPI->ctl1 &= ~0x3000u;
	SPI->ctl4 = 0x8000;
	SPI->ctl5 = 0;
	SPI->clkd = 19;
	spi_set_mode(5);
	spi_set_chnl_len(16);
	SPI->ctl2 = (SPI->ctl2 & ~0x1fu) | 7u;
	SPI->ctl1 |= 3u << 12;
	spi_set_cd(0);
	{ uint32_t t = SPI->ctl0 | 1u << 8; SPI->ctl0 = t & ~(1u << 8); }
	clkd = SPI_CLK / (LCD_HZ << 1);
	if (clkd) clkd--;
	SPI->clkd = clkd;
	spi_set_chnl_len(8);
	spi_set_mode(1);
}

#define C(cmd, n) (0x80u | (n)), (cmd)
#define D(t) (0x40u | ((t) >> 8 & 0x1fu)), ((t) & 0xffu)
static const uint8_t panel_init[] = {
	C(0x11, 0), D(120),
	C(0xb2, 5), 0x0c, 0x0c, 0x00, 0x33, 0x33,
	C(0x35, 1), 0x00,
	C(0x3a, 1), 0x05,
	C(0xb7, 1), 0x75,
	C(0xbb, 1), 0x37,
	C(0xc0, 1), 0x2c,
	C(0xc2, 1), 0x01,
	C(0xc3, 1), 0x0f,
	C(0xc4, 1), 0x20,
	C(0xc6, 1), 0x0f,
	C(0xd0, 2), 0xa7, 0xa1,
	C(0xd0, 2), 0xa4, 0xa1,
	C(0xd6, 1), 0xa1,
	C(0xe0, 14), 0xd0, 0x05, 0x0f, 0x14, 0x15, 0x2f, 0x33, 0x33, 0x44, 0x0f, 0x16, 0x14, 0x15, 0x18,
	C(0xe1, 14), 0xd0, 0x01, 0x07, 0x08, 0x09, 0x23, 0x33, 0x44, 0x45, 0x35, 0x15, 0x16, 0x18, 0x1c,
	C(0x29, 0), D(120),
	C(0x36, 1), 0x00,
	C(0x2a, 4), 0, 0, (LCD_W - 1) >> 8, (LCD_W - 1) & 0xff,
	C(0x2b, 4), 0, 0, (LCD_H - 1) >> 8, (LCD_H - 1) & 0xff,
	C(0x2c, 0),
	0
};

static void panel_exec(const uint8_t *p)
{
	for (;;) {
		uint32_t a = *p++, len;
		if (!a) break;
		len = a & 0x1fu;
		a >>= 5;
		if (a == 4) { spi_send(0, *p++); a = 0; }
		if (a == 0) { while (len--) spi_send(1, *p++); }
		else if (a == 2) { wait_ms(len << 8 | *p++); }
		else break;
	}
}

static void lcd_init(void)
{
	unsigned m = 0;
	AHB_CR(0x1000) = 0x1000;		/* LCM enable */
	MEM4(0x20a00000u) = 0;
	MEM4(0x20a00010u) = 1;
	MEM4(0x20a00014u) = 0xa50100u;
	for (int i = 0; i < 3; i++) {		/* panel reset */
		MEM4(PANEL_RESET + (m << 12)) = 1;
		m ^= 1;
		wait_ms(20);
	}
	spi_init();
	panel_exec(panel_init);

	AHB_CR(0x1000) = 0x800;			/* LCDC enable */
	AHB_CR(0x1004) = 2;
	wait_ms(10);
	AHB_CR(0x2004) = 2;
	LCDC->ctrl |= 1;
	LCDC->ctrl |= 2;
	LCDC->ctrl &= ~4u;
	LCDC->bg_color = LCD_MARKER;
	LCDC->disp_size = LCD_W | LCD_H << 16;
	LCDC->lcm_start = 0;
	LCDC->lcm_size = LCD_W | LCD_H << 16;
	SPI->ctl7 |= 0x80u;
	spi_set_cd(1);
	SPI->ctl7 |= 1u << 14;
	spi_set_chnl_len(17);
	LCDC->cap.ctrl |= 0x20u;
	LCDC->cap.ctrl = (LCDC->cap.ctrl & ~(3u << 6)) | 0u << 6;
	LCDC->ctrl &= ~(7u << 5);
	LCDC->cap.base_addr = SPI_BASE >> 2;
	LCDC->irq.en &= ~1u;
	{
		uint32_t a = LCDC->img.ctrl;
		a &= ~2u;
		a = (a & ~(15u << 4)) | 5u << 4;
		a = (a & ~(3u << 8)) | 2u << 8;
		LCDC->img.ctrl = a;
	}
	LCDC->img.pitch = LCD_W;
	LCDC->img.size_xy = LCD_W | LCD_H << 16;
	LCDC->img.disp_xy = 0;
}

static int lcd_busy;

static void lcd_wait(void)
{
	if (!lcd_busy) return;
	WAIT((LCDC->irq.raw & 1u) == 0);
	LCDC->irq.clr |= 1u;
	lcd_busy = 0;
}

static void lcd_present(const uint16_t *fb)
{
	lcd_wait();
	WAIT(!(SPI->sts2 & 1u << 7));
	WAIT(SPI->sts2 & 1u << 8);
	SPI->ctl7 &= ~(1u << 14);
	spi_set_chnl_len(8);
	spi_send(0, 0x2c);
	SPI->ctl7 |= 1u << 14;
	spi_set_chnl_len(17);
	LCDC->img.y_base_addr = (uint32_t)fb >> 2;
	LCDC->img.ctrl |= 1u;
	WAIT(!(SPI->sts2 & 1u << 7));
	WAIT(SPI->sts2 & 1u << 8);
	spi_set_tx_len(LCD_W * LCD_H, 0);
	SPI->ctl12 |= 2u;
	LCDC->irq.clr |= 1u;
	LCDC->ctrl |= 8u;
	lcd_busy = 1;
}

/* ---- text screen -------------------------------------------------------- */

#define FB ((uint16_t *)FB_ADDR)
#define COLS (LCD_W / 8)
#define ROWS (LCD_H / 16)
#define RGB(r, g, b) (uint16_t)(((r) >> 3) << 11 | ((g) >> 2) << 5 | ((b) >> 3))
static int cur_row;

static void fill(int y0, int h, uint16_t c)
{
	for (int y = y0; y < y0 + h && y < LCD_H; y++)
		for (int x = 0; x < LCD_W; x++)
			FB[y * LCD_W + x] = c;
}

static void put_text(int row, const char *s, uint16_t fg, uint16_t bg)
{
	if (row < 0 || row >= ROWS) return;
	for (int col = 0; col < COLS; col++) {
		uint8_t ch = *s ? (uint8_t)*s++ : ' ';
		const uint8_t *g = &font_8x16[ch * 16];
		for (int y = 0; y < 16; y++) {
			uint16_t *p = &FB[(row * 16 + y) * LCD_W + col * 8];
			uint8_t bits = g[y];
			for (int x = 0; x < 8; x++)
				p[x] = (bits & (0x80 >> x)) ? fg : bg;
		}
	}
}

static char *fmt_u(char *p, uint32_t v)
{
	char tmp[12];
	int n = 0;
	do { tmp[n++] = (char)('0' + v % 10); v /= 10; } while (v);
	while (n) *p++ = tmp[--n];
	*p = 0;
	return p;
}

static char *fmt_x(char *p, uint32_t v)
{
	static const char hex[] = "0123456789abcdef";
	*p++ = '0'; *p++ = 'x';
	for (int i = 28; i >= 0; i -= 4) *p++ = hex[v >> i & 15];
	*p = 0;
	return p;
}

static char *cat(char *p, const char *s)
{
	while (*s) *p++ = *s++;
	*p = 0;
	return p;
}

#define WHITE RGB(255, 255, 255)
#define GREY RGB(150, 160, 170)
#define BLUE RGB(20, 40, 90)
#define GREEN RGB(110, 230, 140)
#define RED RGB(255, 90, 80)
#define BG RGB(8, 10, 16)

static void line(const char *s, uint16_t fg)
{
	put_text(cur_row++, s, fg, BG);
	lcd_present(FB);
}

static void __attribute__((noreturn)) stop(const char *why)
{
	line("", WHITE);
	line(why, RED);
	line("Linux not started.", RED);
	line("Pull the battery for stock:", GREY);
	line("itel-flash --restore", GREY);
	lcd_wait();
	for (;;) __asm__ volatile("wfi");
}

/* ---- timers ------------------------------------------------------------- */

/* Ticks per second of a Unisoc AP timer channel (sc9860 layout), 0 if it
 * does not count. Leaves the channel running free (Linux sets it up again). */
static uint32_t sprd_timer_rate(uint32_t base)
{
	uint32_t t, v0, v1;
	MEM4(base + 0x10) = 0;			/* CTL: stop */
	MEM4(base + 0x14) = 1u << 3;		/* INT: clear, disabled */
	MEM4(base + 0x00) = 0xffffffffu;	/* LOAD_LO */
	MEM4(base + 0x04) = 0;			/* LOAD_HI */
	MEM4(base + 0x10) = 1u << 1 | 1u << 0;	/* enable, periodic */
	wait_ms(2);
	t = ms();
	while (ms() == t) ;
	v0 = MEM4(base + 0x18);			/* VALUE_SHDW_LO (counts down) */
	t = ms();
	while (ms() - t < 100) ;
	v1 = MEM4(base + 0x18);
	MEM4(base + 0x10) = 0;
	return (v0 - v1) * 10u;
}

static uint32_t arch_timer_rate(void)
{
	uint64_t c0, c1;
	uint32_t t = ms();
	while (ms() == t) ;
	c0 = read_cntpct();
	t = ms();
	while (ms() - t < 100) ;
	c1 = read_cntpct();
	return (uint32_t)(c1 - c0) * 10u;
}

static uint32_t round_rate(uint32_t r)
{
	static const uint32_t known[] = { 32768, 26000000, 13000000, 6500000, 24000000, 1000000 };
	for (unsigned i = 0; i < sizeof known / sizeof known[0]; i++) {
		uint32_t k = known[i], d = k / 50;	/* within 2 % */
		if (r > k - d && r < k + d) return k;
	}
	return r;
}

static int patch_rate(uint8_t *dtb, uint32_t size, uint32_t rate)
{
	int n = 0;
	for (uint32_t i = 0; i + 4 <= size; i += 4) {
		if (dtb[i] == 0xf7 && dtb[i + 1] == 0xee && dtb[i + 2] == 0x00 && dtb[i + 3] == 0x01) {
			dtb[i] = (uint8_t)(rate >> 24);
			dtb[i + 1] = (uint8_t)(rate >> 16);
			dtb[i + 2] = (uint8_t)(rate >> 8);
			dtb[i + 3] = (uint8_t)rate;
			n++;
		}
	}
	return n;
}

static void copy_words(uint32_t dst, const uint8_t *src, uint32_t n)
{
	volatile uint32_t *d = (volatile uint32_t *)dst;
	const uint32_t *s = (const uint32_t *)src;
	for (uint32_t i = 0; i < (n + 3) / 4; i++) d[i] = s[i];
}

static uint32_t be32(const uint8_t *p)
{
	return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
}

void loader_main(void)
{
	char buf[64], *p;
	uint32_t r0, r1, ra, frq, zsize, dsize;
	const uint8_t *dtb;

	for (uint8_t *b = __bss_start; b < __bss_end; b++) *b = 0;

	wdg_stop();
	lcd_init();
	fill(0, LCD_H, BG);
	fill(0, 36, BLUE);
	put_text(0, " WeaverOS Linux loader", WHITE, BLUE);
	put_text(1, " itel IT9220 / UMS9117", GREY, BLUE);
	cur_row = 3;
	line("1 watchdogs stopped", GREEN);
	line("2 panel ready", GREEN);

	p = cat(buf, "  cpu ");
	p = fmt_x(p, read_midr());
	p = cat(p, " m");
	fmt_x(p, read_cpsr() & 0x1f);
	line(buf, GREY);

	r0 = round_rate(sprd_timer_rate(0x40220000u));
	r1 = round_rate(sprd_timer_rate(0x40220020u));
	ra = round_rate(arch_timer_rate());
	frq = read_cntfrq();
	p = cat(buf, "  ap timer ");
	p = fmt_u(p, r0);
	p = cat(p, " / ");
	fmt_u(p, r1);
	line(buf, GREY);
	p = cat(buf, "  arm timer ");
	p = fmt_u(p, ra);
	p = cat(p, " f ");
	fmt_u(p, frq);
	line(buf, GREY);

	if (r0 && r1 && r0 == r1) {
		dtb = dtb_sprd_start;
		dsize = (uint32_t)(dtb_sprd_end - dtb_sprd_start);
		p = cat(buf, "3 timer: Unisoc AP ");
		fmt_u(p, r0);
		ra = r0;
	} else if (ra) {
		dtb = dtb_arch_start;
		dsize = (uint32_t)(dtb_arch_end - dtb_arch_start);
		p = cat(buf, "3 timer: Cortex-A7 ");
		fmt_u(p, ra);
	} else {
		stop("3 no running timer found");
	}
	line(buf, GREEN);

	extern uint8_t __bss_end[];
	zsize = (uint32_t)(zimage_end - zimage_start);
	if (be32(dtb) != 0xd00dfeedu || dsize > 0x10000 ||
	    zsize < 0x10000 || ZIMAGE_ADDR + zsize > DTB_ADDR ||
	    (uint32_t)__bss_end > ZIMAGE_ADDR)	/* loader + bss must not overlap the copies */
		stop("4 payload is damaged");
	copy_words(DTB_ADDR, dtb, dsize);
	if (patch_rate((uint8_t *)DTB_ADDR, dsize, ra) < 1)
		stop("4 device tree has no rate slot");
	copy_words(ZIMAGE_ADDR, zimage_start, zsize);
	if (MEM4(ZIMAGE_ADDR + 0x24) != 0x016f2818u)	/* zImage magic */
		stop("4 zImage copy failed");
	p = cat(buf, "4 kernel ");
	p = fmt_u(p, zsize / 1024);
	p = cat(p, " KB, tree ");
	p = fmt_u(p, dsize);
	cat(p, " B");
	line(buf, GREEN);

	if (lcd_timeouts) {
		p = cat(buf, "  lcd timeouts ");
		fmt_u(p, lcd_timeouts);
		line(buf, RED);
	}
	line("5 starting Linux 6.12 ...", WHITE);
	line("  (stuck here = kernel hung", GREY);
	line("   before its screen came up)", GREY);
	lcd_wait();

	boot_linux(ZIMAGE_ADDR, DTB_ADDR);
}
