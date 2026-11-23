// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117) LCD framebuffer.
 *
 * The panel is an ST7789 (240x320) on SPI1. The UMS9117 LCD controller
 * (LCDC) reads an RGB565 image from RAM and streams it into SPI1's TX FIFO,
 * so a frame is "point the image layer at the buffer, start a refresh".
 * The set-up is WeaverOS's proven path (os/userimg/src/lcd_own.c, itself
 * fpdoom's UMS9117 LCD code cut down to this one panel).
 *
 * The WeaverOS Linux loader (os/linux/loader) has normally set the panel up
 * already and left a marker in the LCDC background colour; then this driver
 * only pushes frames. Without the marker (or with ums9117_lcd.reinit=1) it
 * resets and programs the panel itself.
 *
 * There is no vsync and no interrupt use: a kernel thread pushes the
 * framebuffer whenever fbcon (or a write) changed it, and every 200 ms for
 * mmap users, and polls the LCDC's raw "frame done" bit.
 */
#include <linux/backlight.h>
#include <linux/console.h>
#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/fb.h>
#include <linux/io.h>
#include <linux/kthread.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/panic_notifier.h>
#include <linux/platform_device.h>
#include <linux/printk.h>
#include <linux/wait.h>

#include "ums9117-adi.h"

#define LCD_W 240
#define LCD_H 320
#define LCD_MARKER 0x00010203u	/* LCDC bg_color once set up (loader or us) */
#define LCD_HZ 48000000u
#define SPI_CLK 192000000u
#define SPI1_PHYS 0x70b00000u

/* SPI (fpdoom lcd_spi.h), byte offsets */
#define SPI_TXD		0x00
#define SPI_CLKD	0x04
#define SPI_CTL0	0x08
#define SPI_CTL1	0x0c
#define SPI_CTL2	0x10
#define SPI_CTL4	0x18
#define SPI_CTL5	0x1c
#define SPI_INT_EN	0x20
#define SPI_INT_CLR	0x24
#define SPI_INT_RAW	0x28
#define SPI_STS2	0x34
#define SPI_CTL7	0x4c
#define SPI_CTL8	0x54
#define SPI_CTL9	0x58
#define SPI_CTL12	0x64

/* LCDC */
#define LCDC_CTRL	0x000
#define LCDC_DISP_SIZE	0x004
#define LCDC_LCM_START	0x008
#define LCDC_LCM_SIZE	0x00c
#define LCDC_BG_COLOR	0x010
#define LCDC_IMG_CTRL	0x020
#define LCDC_IMG_YBASE	0x024
#define LCDC_IMG_SIZE	0x02c
#define LCDC_IMG_PITCH	0x030
#define LCDC_IMG_DISP	0x034
#define LCDC_CAP_CTRL	0x0e0
#define LCDC_CAP_BASE	0x0e4
#define LCDC_IRQ_EN	0x110
#define LCDC_IRQ_CLR	0x114
#define LCDC_IRQ_RAW	0x11c

/*
 * Backlight: the SC2720 "white LED" block, PMIC offsets 0x180..0x1cc, ADI
 * alias 0x40608000 + offset. Traced in the stock kernel.bin (VA = 0x80E65E00
 * + file offset):
 *  - 0x80f470fe (analog device 0, "LCMBackLight"): on ORs 0x3000, 3, 0x30 and
 *    0x300 into 0x180 (a read-modify-write each); off clears bit 12 only.
 *  - 0x80f471b2 reads 0x180 bit 12 as "is the backlight on" (literal at
 *    0x80f47320); fpdoom's is_whtled_on() agrees.
 *  - 0x80f4700c (analog device 1, "LCMBrightness duty", 0..255): sets bits
 *    5:0 of 0x1b8, 0x1bc, 0x1c0 and 0x1c4 to 0x2d, then writes
 *    (duty << 8) | 0xff to 0x188, 0x198, 0x1a8 and 0x1cc. Duty 0 only clears
 *    bit 12 of 0x180 and returns.
 */
#define WLED_BASE	0x40608180u
#define WLED_ON_BITS	(0x3000u | 0x3u | 0x30u | 0x300u)
#define WLED_PWR_BIT	BIT(12)
#define WLED_MAX	255

static const u16 wled_mode_regs[] = { 0x1b8, 0x1bc, 0x1c0, 0x1c4 };
static const u16 wled_duty_regs[] = { 0x188, 0x198, 0x1a8, 0x1cc };

static bool reinit;
module_param(reinit, bool, 0444);
MODULE_PARM_DESC(reinit, "always reset and set up the panel");

/* AP CPU clock source (0x20E00054 bits 1:0) while screen is blanked:
 * 1 = TWPLL 512 MHz (default), 2 = TWPLL 768 MHz, 3 = keep MPLL 1000 MHz.
 * 0 (26 MHz) is disallowed to protect mocord's 4.6 ms GSM DSP deadline. */
static unsigned int sleep_cpu_src = 1;
module_param(sleep_cpu_src, uint, 0644);
MODULE_PARM_DESC(sleep_cpu_src, "AP CPU clock mux while screen blanked (1=512M, 2=768M, 3=off)");

struct ulcd {
	struct device *dev;
	void __iomem *lcdc, *spi, *ahb, *apb, *lcm, *spiclk, *rst;
	struct fb_info *info;
	void *fb;
	dma_addr_t fb_dma;
	/* The thread copies fb here and the DMA reads this copy, so a frame
	 * drawn while the panel is being written never tears. */
	void *shadow;
	dma_addr_t shadow_dma;
	wait_queue_head_t kick;		/* fb marked dirty: wake the thread */
	wait_queue_head_t vsync;	/* a frame finished */
	unsigned long done_frames;
	struct task_struct *thread;
	atomic_t dirty;
	/* LCDC/SPI serialization: normal thread/probe paths hold hw_lock
	 * (preemptible mutex, never masking hard IRQs across 20-150 ms SPI
	 * waits) and claim hw_busy; non-panic console checks hw_busy without
	 * blocking, and panic/oops takes over unconditionally. */
	struct mutex hw_lock;
	atomic_t hw_busy;
	bool busy;		/* a frame is in flight */
	unsigned long timeouts, frames, sync_frames;
	unsigned long con_seen, con_stall;
	bool ready;
	bool blanked;		/* fb_blank != unblank: no frames, backlight off */
	bool sleeping;		/* panel in SLPIN and LCDC/LCM/SPI1 clocks gated */
	u32 saved_cpu_src;	/* AP CPU mux 0x20E00054 saved across blank */
	struct ums9117_adi adi;
	struct backlight_device *bl;
	struct console con;
	struct notifier_block panic_nb;
	u32 pseudo_palette[16];
};

/* ---- bounded waits (never hang the kernel on a stuck bus) ---------- */

/* Bounded by time and, in case the clocksource is not running yet (or at
 * all: this is a new board), by a loop count too. */
#define WAIT_US(l, cond, us) ({ \
	ktime_t t_ = ktime_add_us(ktime_get(), (us)); int ok_ = 1; \
	unsigned long n_ = 0; \
	while (cond) { \
		if (++n_ > 4000000ul || ktime_after(ktime_get(), t_)) { \
			(l)->timeouts++; ok_ = 0; break; } \
		cpu_relax(); \
	} ok_; })

static inline u32 rd(void __iomem *b, u32 o) { return readl_relaxed(b + o); }
static inline void wr(void __iomem *b, u32 o, u32 v) { writel_relaxed(v, b + o); }
static inline void rmw(void __iomem *b, u32 o, u32 clr, u32 set)
{
	wr(b, o, (rd(b, o) & ~clr) | set);
}

/* ---- SPI ------------------------------------------------------------ */

static void spi_set_chnl_len(struct ulcd *l, unsigned int v)
{
	rmw(l->spi, SPI_CTL0, 0x1fu << 2, (v & 0x1fu) << 2);
}

static void spi_set_mode(struct ulcd *l, unsigned int v)
{
	rmw(l->spi, SPI_CTL7, 7u << 3, v << 3);
}

static void spi_set_cd(struct ulcd *l, unsigned int data)
{
	rmw(l->spi, SPI_CTL8, 1u << 15, data << 15);
}

static void spi_set_tx_len(struct ulcd *l, unsigned int len, unsigned int dummy)
{
	u32 a = rd(l->spi, SPI_CTL8) & ~0x3ffu, b = rd(l->spi, SPI_CTL9) & ~0xffffu;

	wr(l->spi, SPI_CTL8, a | dummy << 4 | len >> 16);
	wr(l->spi, SPI_CTL9, b | (len & 0xffffu));
}

static void spi_wait_tx(struct ulcd *l)
{
	WAIT_US(l, !(rd(l->spi, SPI_INT_RAW) & BIT(8)), 100000);
	rmw(l->spi, SPI_INT_CLR, 0, BIT(8));
	WAIT_US(l, rd(l->spi, SPI_STS2) & BIT(8), 100000);
	WAIT_US(l, !(rd(l->spi, SPI_STS2) & BIT(7)), 100000);
}

/* idx 0 = command byte, 1 = data byte */
static void spi_send(struct ulcd *l, unsigned int idx, unsigned int v)
{
	if (!idx)
		spi_set_cd(l, 0);
	spi_set_tx_len(l, 1, 0);
	rmw(l->spi, SPI_CTL12, 0, 2);
	wr(l->spi, SPI_TXD, v);
	spi_wait_tx(l);
	if (!idx)
		spi_set_cd(l, 1);
}

static void spi_init(struct ulcd *l)
{
	unsigned int clkd;
	u32 t;

	wr(l->apb, 0x1134, 0x200);		/* SPI1 enable */
	wr(l->spiclk, 0x54, 3);			/* SPI1 clock: 192 MHz */
	udelay(10);
	wr(l->rst, 0x1004, 0x40);		/* SPI1 reset */
	udelay(50);
	wr(l->rst, 0x2004, 0x40);
	udelay(50);
	wr(l->spi, SPI_INT_EN, 0);
	wr(l->spi, SPI_CTL0, 0xf00u | 2u | 8u << 2);
	rmw(l->spi, SPI_CTL1, 0x3000u, 0);
	wr(l->spi, SPI_CTL4, 0x8000);
	wr(l->spi, SPI_CTL5, 0);
	wr(l->spi, SPI_CLKD, 19);
	spi_set_mode(l, 5);
	spi_set_chnl_len(l, 16);
	rmw(l->spi, SPI_CTL2, 0x1fu, 7u);
	rmw(l->spi, SPI_CTL1, 0, 3u << 12);
	spi_set_cd(l, 0);
	t = rd(l->spi, SPI_CTL0) | BIT(8);
	wr(l->spi, SPI_CTL0, t & ~BIT(8));	/* chip select 0 */
	clkd = SPI_CLK / (LCD_HZ << 1);
	if (clkd)
		clkd--;
	wr(l->spi, SPI_CLKD, clkd);
	spi_set_chnl_len(l, 8);
	spi_set_mode(l, 1);
}

/* ---- panel (ST7789, fpdoom cmd8966) ---------------------------------- */

#define C(cmd, n) (0x80u | (n)), (cmd)
#define D(ms) (0x40u | ((ms) >> 8 & 0x1fu)), ((ms) & 0xffu)
static const u8 panel_init[] = {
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

static void panel_exec(struct ulcd *l, const u8 *p)
{
	for (;;) {
		u32 a = *p++, len;

		if (!a)
			break;
		len = a & 0x1fu;
		a >>= 5;
		if (a == 4) {
			spi_send(l, 0, *p++);
			a = 0;
		}
		if (a == 0) {
			while (len--)
				spi_send(l, 1, *p++);
		} else if (a == 2) {
			msleep(len << 8 | *p++);
		} else {
			break;
		}
	}
}

static void panel_reset(struct ulcd *l)
{
	unsigned int m = 0;
	int i;

	/* fpdoom lcm_reset: 0x402e160c, +0x1000 set, +0x2000 clear */
	for (i = 0; i < 3; i++) {
		wr(l->apb, 0x060c + (m << 12) + 0x1000, 1);
		m ^= 1;
		msleep(20);
	}
}

/* ---- LCDC ------------------------------------------------------------- */

static void lcdc_init(struct ulcd *l)
{
	u32 a;

	wr(l->ahb, 0x1000, 0x800);	/* LCDC enable */
	wr(l->ahb, 0x1004, 2);		/* soft reset */
	msleep(10);
	wr(l->ahb, 0x2004, 2);
	rmw(l->lcdc, LCDC_CTRL, 0, 1);
	rmw(l->lcdc, LCDC_CTRL, 0, 2);	/* fmark mode */
	rmw(l->lcdc, LCDC_CTRL, 4, 0);
	wr(l->lcdc, LCDC_BG_COLOR, LCD_MARKER);
	wr(l->lcdc, LCDC_DISP_SIZE, LCD_W | LCD_H << 16);
	wr(l->lcdc, LCDC_LCM_START, 0);
	wr(l->lcdc, LCDC_LCM_SIZE, LCD_W | LCD_H << 16);
	/* refresh init: TX hold, data, RGB565 on a 17-bit channel (spi mode 1) */
	rmw(l->spi, SPI_CTL7, 0, 0x80u);
	spi_set_cd(l, 1);
	rmw(l->spi, SPI_CTL7, 0, BIT(14));
	spi_set_chnl_len(l, 17);
	rmw(l->lcdc, LCDC_CAP_CTRL, 0, 0x20u);
	rmw(l->lcdc, LCDC_CAP_CTRL, 3u << 6, 0);	/* output to SPI */
	rmw(l->lcdc, LCDC_CTRL, 7u << 5, 0);
	wr(l->lcdc, LCDC_CAP_BASE, (SPI1_PHYS + SPI_TXD) >> 2);
	rmw(l->lcdc, LCDC_IRQ_EN, 1, 0);		/* we poll the raw bit */
	a = rd(l->lcdc, LCDC_IMG_CTRL);
	a &= ~2u;				/* no colour key */
	a = (a & ~(15u << 4)) | 5u << 4;	/* RGB565 */
	a = (a & ~(3u << 8)) | 2u << 8;		/* little endian */
	wr(l->lcdc, LCDC_IMG_CTRL, a);
	wr(l->lcdc, LCDC_IMG_PITCH, LCD_W);
	wr(l->lcdc, LCDC_IMG_SIZE, LCD_W | LCD_H << 16);
	wr(l->lcdc, LCDC_IMG_DISP, 0);
}

static void ulcd_setup(struct ulcd *l)
{
	wr(l->ahb, 0x1000, 0x1000);	/* LCM enable */
	wr(l->lcm, 0x00, 0);
	wr(l->lcm, 0x10, 1);
	wr(l->lcm, 0x14, 0xa50100u);
	panel_reset(l);
	spi_init(l);
	panel_exec(l, panel_init);
	lcdc_init(l);
}

static bool ulcd_marked(struct ulcd *l)
{
	/* never touch the LCDC while its bus clock is gated (lcd_own.c) */
	if (!(rd(l->ahb, 0) & 0x800))
		return false;
	return rd(l->lcdc, LCDC_BG_COLOR) == LCD_MARKER &&
	       rd(l->lcdc, LCDC_CAP_BASE) == (SPI1_PHYS >> 2) &&
	       (rd(l->spi, SPI_CTL7) & BIT(14));
}

/* Start pushing the framebuffer (hw_lock held). A frame still in flight
 * is waited for first (bounded). */
static void ulcd_start(struct ulcd *l, dma_addr_t src)
{
	if (l->busy) {
		WAIT_US(l, !(rd(l->lcdc, LCDC_IRQ_RAW) & 1), 150000);
		rmw(l->lcdc, LCDC_IRQ_CLR, 0, 1);
		l->busy = false;
	}
	WAIT_US(l, !(rd(l->spi, SPI_STS2) & BIT(7)), 20000);
	WAIT_US(l, rd(l->spi, SPI_STS2) & BIT(8), 20000);
	/* page reset: RAMWR again at 8 bits, then back to 17-bit RGB565 */
	rmw(l->spi, SPI_CTL7, BIT(14), 0);
	spi_set_chnl_len(l, 8);
	spi_send(l, 0, 0x2c);
	rmw(l->spi, SPI_CTL7, 0, BIT(14));
	spi_set_chnl_len(l, 17);
	wr(l->lcdc, LCDC_IMG_YBASE, (u32)src >> 2);
	rmw(l->lcdc, LCDC_IMG_CTRL, 0, 1);
	WAIT_US(l, !(rd(l->spi, SPI_STS2) & BIT(7)), 20000);
	WAIT_US(l, rd(l->spi, SPI_STS2) & BIT(8), 20000);
	spi_set_tx_len(l, LCD_W * LCD_H, 0);
	rmw(l->spi, SPI_CTL12, 0, 2);
	rmw(l->lcdc, LCDC_IRQ_CLR, 0, 1);
	wmb();
	rmw(l->lcdc, LCDC_CTRL, 0, 8);		/* start refresh */
	l->busy = true;
	WRITE_ONCE(l->frames, l->frames + 1);
}

/* Is the frame in flight done? (hw_busy owned) */
static bool ulcd_done(struct ulcd *l)
{
	if (l->busy && (rd(l->lcdc, LCDC_IRQ_RAW) & 1)) {
		rmw(l->lcdc, LCDC_IRQ_CLR, 0, 1);
		l->busy = false;
	}
	return !l->busy;
}

static void ulcd_hw_lock(struct ulcd *l)
{
	mutex_lock(&l->hw_lock);
	while (atomic_cmpxchg(&l->hw_busy, 0, 1) != 0)
		usleep_range(1000, 2000);
}

static void ulcd_hw_unlock(struct ulcd *l)
{
	atomic_set_release(&l->hw_busy, 0);
	mutex_unlock(&l->hw_lock);
}

/* Push one frame from any context and busy-wait for it (console stall,
 * panic). Never sleeps or masks hard IRQs; bounded. */
static void ulcd_push_sync(struct ulcd *l)
{
	bool acquired = false;

	if (!READ_ONCE(l->ready) || READ_ONCE(l->sleeping))
		return;
	if (atomic_cmpxchg(&l->hw_busy, 0, 1) == 0) {
		acquired = true;
	} else if (!oops_in_progress) {
		/* Refresh thread already owns the hardware (not stalled). */
		return;
	}
	ulcd_start(l, l->fb_dma);
	WAIT_US(l, !(rd(l->lcdc, LCDC_IRQ_RAW) & 1), 150000);
	ulcd_done(l);
	l->busy = false;
	l->sync_frames++;
	if (acquired)
		atomic_set_release(&l->hw_busy, 0);
}

/* Push one frame from the thread: start under the mutex, then sleep while
 * the LCDC's DMA runs. Hard IRQs and preemption stay enabled throughout. */
static void ulcd_push(struct ulcd *l)
{
	ktime_t end;
	bool done;

	/* the previous thread frame is done (we waited for it), and console
	 * pushes read fb itself, so the shadow is free to fill */
	if (l->shadow)
		memcpy(l->shadow, l->fb, LCD_W * LCD_H * 2);
	ulcd_hw_lock(l);
	if (READ_ONCE(l->blanked) || l->sleeping) {
		/* ulcd_blank(off) raced ahead and gated clocks / slept panel:
		 * leave dirty set so unblank pushes the frame immediately. */
		atomic_set(&l->dirty, 1);
		ulcd_hw_unlock(l);
		return;
	}
	if (!ulcd_marked(l)) {
		dev_warn(l->dev, "panel set-up lost, setting it up again\n");
		WRITE_ONCE(l->ready, false);
		l->busy = false;
		ulcd_setup(l);
		WRITE_ONCE(l->ready, true);
	}
	ulcd_start(l, l->shadow ? l->shadow_dma : l->fb_dma);
	ulcd_hw_unlock(l);

	end = ktime_add_ms(ktime_get(), 150);
	for (;;) {
		usleep_range(2000, 4000);
		ulcd_hw_lock(l);
		done = ulcd_done(l);
		ulcd_hw_unlock(l);
		if (done)
			break;
		if (ktime_after(ktime_get(), end)) {
			l->timeouts++;
			break;
		}
	}
	WRITE_ONCE(l->done_frames, l->done_frames + 1);
	wake_up_all(&l->vsync);
}

/* Sleep until the fb is marked dirty (or 200 ms pass), so a frame starts
 * as soon as it is drawn instead of up to 20 ms later: that delay varied
 * frame to frame and showed as judder in animations. */
static void ulcd_wait_dirty(struct ulcd *l)
{
	wait_event_idle_timeout(l->kick, atomic_read(&l->dirty) || kthread_should_stop(),
				msecs_to_jiffies(200));
}

static int ulcd_thread(void *data)
{
	struct ulcd *l = data;
	unsigned long last = jiffies;

	while (!kthread_should_stop()) {
		if (READ_ONCE(l->blanked)) {
			/* dirty stays set: unblank wakes us and pushes the frame */
			wait_event_interruptible(l->kick,
				!READ_ONCE(l->blanked) || kthread_should_stop());
			continue;
		}
		if (atomic_xchg(&l->dirty, 0) ||
		    time_after(jiffies, last + msecs_to_jiffies(200))) {
			ulcd_push(l);
			last = jiffies;
		}
		ulcd_wait_dirty(l);
	}
	return 0;
}

/* ---- fbdev ------------------------------------------------------------ */

static void ulcd_touch(struct fb_info *info)
{
	struct ulcd *l = info->par;

	atomic_set(&l->dirty, 1);
	if (!READ_ONCE(l->blanked))
		wake_up(&l->kick);
}

static void ulcd_fillrect(struct fb_info *info, const struct fb_fillrect *r)
{
	sys_fillrect(info, r);
	ulcd_touch(info);
}

static void ulcd_copyarea(struct fb_info *info, const struct fb_copyarea *a)
{
	sys_copyarea(info, a);
	ulcd_touch(info);
}

static void ulcd_imageblit(struct fb_info *info, const struct fb_image *i)
{
	sys_imageblit(info, i);
	ulcd_touch(info);
}

static ssize_t ulcd_write(struct fb_info *info, const char __user *buf,
			  size_t count, loff_t *ppos)
{
	ssize_t r = fb_sys_write(info, buf, count, ppos);

	ulcd_touch(info);
	return r;
}

static int ulcd_mmap(struct fb_info *info, struct vm_area_struct *vma)
{
	struct ulcd *l = info->par;

	return dma_mmap_coherent(l->dev, vma, l->fb, l->fb_dma, info->fix.smem_len);
}

static int ulcd_setcolreg(unsigned int regno, unsigned int red,
			  unsigned int green, unsigned int blue,
			  unsigned int transp, struct fb_info *info)
{
	u32 *pal = info->pseudo_palette;

	if (regno >= 16)
		return -EINVAL;
	pal[regno] = (red >> 11) << 11 | (green >> 10) << 5 | (blue >> 11);
	return 0;
}

/* ---- backlight ---------------------------------------------------------- */

static int wled_set(struct ulcd *l, int level)
{
	int i, ret;

	if (level <= 0) {
		/* Stock (0x80f470e0 / 0x80f4715e) clears bit 12 only, and on the
		 * phone that left the light on (2026-11-13: brightness 0, screen
		 * lit). Undo everything "on" sets: duty 0, then every enable bit. */
		for (i = 0; i < ARRAY_SIZE(wled_duty_regs); i++)
			ums9117_adi_write(&l->adi, WLED_BASE - 0x180 + wled_duty_regs[i], 0);
		return ums9117_adi_update(&l->adi, WLED_BASE,
					  WLED_ON_BITS | WLED_PWR_BIT, 0);
	}

	for (i = 0; i < ARRAY_SIZE(wled_mode_regs); i++) {
		ret = ums9117_adi_update(&l->adi, WLED_BASE - 0x180 + wled_mode_regs[i],
					 0x3f, 0x2d);
		if (ret)
			return ret;
	}
	for (i = 0; i < ARRAY_SIZE(wled_duty_regs); i++)
		ums9117_adi_write(&l->adi, WLED_BASE - 0x180 + wled_duty_regs[i],
				  level << 8 | 0xff);
	return ums9117_adi_update(&l->adi, WLED_BASE, 0, WLED_ON_BITS);
}

static int ulcd_bl_update(struct backlight_device *bd)
{
	struct ulcd *l = bl_get_data(bd);

	return wled_set(l, backlight_get_brightness(bd));
}

static const struct backlight_ops ulcd_bl_ops = {
	.options	= BL_CORE_SUSPENDRESUME,
	.update_status	= ulcd_bl_update,
};

static void ulcd_bl_register(struct ulcd *l)
{
	struct backlight_properties p = {
		.type = BACKLIGHT_RAW,
		.max_brightness = WLED_MAX,
		.brightness = WLED_MAX,
		.power = BACKLIGHT_POWER_ON,
	};

	l->adi.base = devm_ioremap(l->dev, UMS9117_ADI_PHYS, UMS9117_ADI_SIZE);
	if (!l->adi.base) {
		dev_warn(l->dev, "no ADI mapping, no backlight control\n");
		return;
	}
	/* Registers stay as the loader/stock kernel left them until the first
	 * write to brightness or blank. */
	l->bl = devm_backlight_device_register(l->dev, "ums9117-bl", l->dev, l,
					       &ulcd_bl_ops, &p);
	if (IS_ERR(l->bl)) {
		dev_warn(l->dev, "backlight device failed: %ld\n", PTR_ERR(l->bl));
		l->bl = NULL;
	}
}

/* Put ST7789 into DISPOFF+SLPIN, gate LCDC/LCM/SPI1 clocks, and drop the AP
 * CPU clock mux (0x20E00054) to TWPLL 512/768 MHz while the screen is off. */
static void ulcd_enter_sleep(struct ulcd *l)
{
	u32 src;

	if (l->sleeping)
		return;
	if (l->busy) {
		WAIT_US(l, !(rd(l->lcdc, LCDC_IRQ_RAW) & 1), 150000);
		rmw(l->lcdc, LCDC_IRQ_CLR, 0, 1);
		l->busy = false;
	}
	WAIT_US(l, !(rd(l->spi, SPI_STS2) & BIT(7)), 20000);
	WAIT_US(l, rd(l->spi, SPI_STS2) & BIT(8), 20000);
	rmw(l->spi, SPI_CTL7, BIT(14), 0);
	spi_set_chnl_len(l, 8);
	spi_send(l, 0, 0x28);		/* ST7789 DISPOFF */
	msleep(10);
	spi_send(l, 0, 0x10);		/* ST7789 SLPIN */
	msleep(120);

	rmw(l->lcdc, LCDC_CTRL, 1, 0);	/* disable LCDC */
	wr(l->ahb, 0x2000, 0x800);	/* gate LCDC clock */
	wr(l->ahb, 0x2000, 0x1000);	/* gate LCM clock */
	wr(l->apb, 0x2134, 0x200);	/* gate SPI1 clock */
	WRITE_ONCE(l->sleeping, true);

	src = READ_ONCE(sleep_cpu_src);
	l->saved_cpu_src = rd(l->ahb, 0x54) & 3u;
	if ((src == 1 || src == 2) && l->saved_cpu_src > src)
		rmw(l->ahb, 0x54, 3u, src);
}

static void ulcd_exit_sleep(struct ulcd *l)
{
	if (!l->sleeping)
		return;
	if (l->saved_cpu_src >= 1 && l->saved_cpu_src <= 3)
		rmw(l->ahb, 0x54, 3u, l->saved_cpu_src);

	wr(l->apb, 0x1134, 0x200);	/* ungate SPI1 clock */
	wr(l->ahb, 0x1000, 0x1000);	/* ungate LCM clock */
	wr(l->ahb, 0x1000, 0x800);	/* ungate LCDC clock */
	rmw(l->lcdc, LCDC_CTRL, 0, 1);	/* re-enable LCDC */
	WAIT_US(l, !(rd(l->spi, SPI_STS2) & BIT(7)), 20000);
	WAIT_US(l, rd(l->spi, SPI_STS2) & BIT(8), 20000);
	rmw(l->spi, SPI_CTL7, BIT(14), 0);
	spi_set_chnl_len(l, 8);
	spi_send(l, 0, 0x11);		/* ST7789 SLPOUT */
	msleep(120);
	spi_send(l, 0, 0x29);		/* ST7789 DISPON */
	rmw(l->spi, SPI_CTL7, 0, BIT(14));
	spi_set_chnl_len(l, 17);
	if (!ulcd_marked(l))
		ulcd_setup(l);
	WRITE_ONCE(l->sleeping, false);
}

static int ulcd_blank(int blank, struct fb_info *info)
{
	struct ulcd *l = info->par;
	bool off = blank != FB_BLANK_UNBLANK;

	/* The backlight itself follows through the backlight core's fb blank
	 * notifier (it sets BL_CORE_FBBLANK, which makes brightness 0, and
	 * calls ulcd_bl_update) right after this returns. */
	if (off) {
		WRITE_ONCE(l->blanked, true);
		ulcd_hw_lock(l);
		ulcd_enter_sleep(l);
		ulcd_hw_unlock(l);
	} else {
		ulcd_hw_lock(l);
		ulcd_exit_sleep(l);
		ulcd_hw_unlock(l);
		WRITE_ONCE(l->blanked, false);
		atomic_set(&l->dirty, 1);
		wake_up(&l->kick);
	}
	return 0;
}

/* FBIO_WAITFORVSYNC: wait for the next frame to finish on the panel
 * (100 ms at most; blanked: at once). */
static int ulcd_ioctl(struct fb_info *info, unsigned int cmd, unsigned long arg)
{
	struct ulcd *l = info->par;
	unsigned long n;
	long t;

	if (cmd != FBIO_WAITFORVSYNC)
		return -ENOTTY;
	if (READ_ONCE(l->blanked))
		return 0;
	n = READ_ONCE(l->done_frames);
	t = wait_event_interruptible_timeout(l->vsync, READ_ONCE(l->done_frames) != n,
					     msecs_to_jiffies(100));
	if (t < 0)
		return t;
	return t ? 0 : -ETIMEDOUT;
}

static const struct fb_ops ulcd_ops = {
	.owner		= THIS_MODULE,
	.fb_read	= fb_sys_read,
	.fb_write	= ulcd_write,
	.fb_fillrect	= ulcd_fillrect,
	.fb_copyarea	= ulcd_copyarea,
	.fb_imageblit	= ulcd_imageblit,
	.fb_mmap	= ulcd_mmap,
	.fb_setcolreg	= ulcd_setcolreg,
	.fb_blank	= ulcd_blank,
	.fb_ioctl	= ulcd_ioctl,
};

/*
 * Safety net for a board nobody has booted Linux on: if the refresh thread
 * stops making progress (no timer interrupt, a hang), kernel messages would
 * sit in the framebuffer unseen. This console (console=itellcd on the
 * command line) watches printk; after 20 messages without a thread frame it
 * pushes one itself, busy-waiting. The panic notifier does the same.
 */
static void ulcd_con_write(struct console *con, const char *s, unsigned int n)
{
	struct ulcd *l = container_of(con, struct ulcd, con);
	unsigned long frames;

	if (READ_ONCE(l->blanked) && !oops_in_progress)
		return;
	frames = READ_ONCE(l->frames);
	if (frames != l->con_seen) {
		l->con_seen = frames;
		l->con_stall = 0;
		return;
	}
	if (++l->con_stall >= 20) {
		l->con_stall = 0;
		if (oops_in_progress) {
			ulcd_push_sync(l);
			l->con_seen = READ_ONCE(l->frames);
		} else {
			atomic_set(&l->dirty, 1);
			wake_up_interruptible(&l->kick);
		}
	}
}

static int ulcd_panic(struct notifier_block *nb, unsigned long ev, void *p)
{
	struct ulcd *l = container_of(nb, struct ulcd, panic_nb);

	/* let fbcon draw the panic text first: it prints after the notifiers,
	 * so push now and again from the console hook */
	l->con_stall = 19;
	ulcd_push_sync(l);
	return NOTIFY_DONE;
}

static void __iomem *map_reg(struct platform_device *pdev, int i)
{
	struct resource *r = platform_get_resource(pdev, IORESOURCE_MEM, i);
	void __iomem *b;

	/* plain ioremap, no request: the clock/reset blocks are shared with
	 * the keypad driver */
	if (!r)
		return IOMEM_ERR_PTR(-EINVAL);
	b = devm_ioremap(&pdev->dev, r->start, resource_size(r));
	return b ? b : IOMEM_ERR_PTR(-ENOMEM);
}

static int ulcd_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct fb_info *info;
	struct ulcd *l;
	int ret;

	info = framebuffer_alloc(sizeof(*l), dev);
	if (!info)
		return -ENOMEM;
	l = info->par;
	l->dev = dev;
	l->info = info;
	mutex_init(&l->hw_lock);
	atomic_set(&l->hw_busy, 0);

	l->lcdc = map_reg(pdev, 0);
	l->spi = map_reg(pdev, 1);
	l->ahb = map_reg(pdev, 2);
	l->apb = map_reg(pdev, 3);
	l->lcm = map_reg(pdev, 4);
	l->spiclk = map_reg(pdev, 5);
	l->rst = map_reg(pdev, 6);
	if (IS_ERR(l->lcdc) || IS_ERR(l->spi) || IS_ERR(l->ahb) || IS_ERR(l->apb) ||
	    IS_ERR(l->lcm) || IS_ERR(l->spiclk) || IS_ERR(l->rst)) {
		ret = -ENOMEM;
		goto err;
	}

	ret = dma_set_mask_and_coherent(dev, DMA_BIT_MASK(32));
	if (ret)
		goto err;
	l->fb = dma_alloc_coherent(dev, PAGE_ALIGN(LCD_W * LCD_H * 2), &l->fb_dma, GFP_KERNEL);
	if (!l->fb) {
		ret = -ENOMEM;
		goto err;
	}
	memset(l->fb, 0, LCD_W * LCD_H * 2);
	/* no shadow (low memory): frames come straight from fb, as before */
	l->shadow = dma_alloc_coherent(dev, PAGE_ALIGN(LCD_W * LCD_H * 2), &l->shadow_dma, GFP_KERNEL);
	init_waitqueue_head(&l->kick);
	init_waitqueue_head(&l->vsync);

	strscpy(info->fix.id, "ums9117-lcd", sizeof(info->fix.id));
	info->fix.type = FB_TYPE_PACKED_PIXELS;
	info->fix.visual = FB_VISUAL_TRUECOLOR;
	info->fix.line_length = LCD_W * 2;
	info->fix.smem_start = l->fb_dma;
	info->fix.smem_len = PAGE_ALIGN(LCD_W * LCD_H * 2);
	info->fix.accel = FB_ACCEL_NONE;
	info->var.xres = info->var.xres_virtual = LCD_W;
	info->var.yres = info->var.yres_virtual = LCD_H;
	info->var.bits_per_pixel = 16;
	info->var.red = (struct fb_bitfield){ 11, 5, 0 };
	info->var.green = (struct fb_bitfield){ 5, 6, 0 };
	info->var.blue = (struct fb_bitfield){ 0, 5, 0 };
	info->var.activate = FB_ACTIVATE_NOW;
	info->var.width = 37;	/* mm, 2.4" panel */
	info->var.height = 49;
	info->var.vmode = FB_VMODE_NONINTERLACED;
	info->screen_buffer = l->fb;
	info->screen_size = LCD_W * LCD_H * 2;
	info->fbops = &ulcd_ops;
	info->flags = FBINFO_VIRTFB;
	info->pseudo_palette = l->pseudo_palette;

	if (reinit || !ulcd_marked(l)) {
		dev_info(dev, "setting up the panel\n");
		ulcd_setup(l);
	} else {
		dev_info(dev, "panel already set up by the loader\n");
	}

	WRITE_ONCE(l->ready, true);
	ret = register_framebuffer(info);
	if (ret)
		goto err_dma;
	platform_set_drvdata(pdev, l);
	ulcd_push_sync(l);	/* fbcon's first screen, even if no thread runs */

	atomic_set(&l->dirty, 1);
	l->thread = kthread_run(ulcd_thread, l, "ums9117-lcd");
	if (IS_ERR(l->thread)) {
		ret = PTR_ERR(l->thread);
		unregister_framebuffer(info);
		goto err_dma;
	}
	ulcd_bl_register(l);

	strscpy(l->con.name, "itellcd", sizeof(l->con.name));
	l->con.write = ulcd_con_write;
	l->con.flags = CON_PRINTBUFFER;
	l->con.index = -1;
	register_console(&l->con);
	l->panic_nb.notifier_call = ulcd_panic;
	atomic_notifier_chain_register(&panic_notifier_list, &l->panic_nb);

	dev_info(dev, "fb%d: %dx%d RGB565 at %pad\n", info->node, LCD_W, LCD_H, &l->fb_dma);
	return 0;

err_dma:
	if (l->shadow)
		dma_free_coherent(dev, PAGE_ALIGN(LCD_W * LCD_H * 2), l->shadow, l->shadow_dma);
	dma_free_coherent(dev, PAGE_ALIGN(LCD_W * LCD_H * 2), l->fb, l->fb_dma);
err:
	framebuffer_release(info);
	return ret;
}

static ssize_t stats_show(struct device *dev, struct device_attribute *a, char *buf)
{
	struct ulcd *l = dev_get_drvdata(dev);

	return sysfs_emit(buf, "frames %lu sync %lu timeouts %lu\n",
			  l->frames, l->sync_frames, l->timeouts);
}
static DEVICE_ATTR_RO(stats);

static struct attribute *ulcd_attrs[] = { &dev_attr_stats.attr, NULL };
ATTRIBUTE_GROUPS(ulcd);

static const struct of_device_id ulcd_of_match[] = {
	{ .compatible = "itel,ums9117-lcd" },
	{ }
};

static struct platform_driver ulcd_driver = {
	.probe = ulcd_probe,
	.driver = {
		.name = "ums9117-lcd",
		.of_match_table = ulcd_of_match,
		.dev_groups = ulcd_groups,
		.suppress_bind_attrs = true,
	},
};
builtin_platform_driver(ulcd_driver);
