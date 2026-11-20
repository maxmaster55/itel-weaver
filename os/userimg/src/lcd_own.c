/* WeaverOS's own panel path for the hosted build (docs/calls-and-sms.md).
 *
 * The hosted build keeps the stock kernel and radio alive, but the stock
 * flush path (GUILCD / ui_layer / LCD_InvalidateRect) kept leaving the panel
 * black on flashed images (docs/boot-flash-recovery.md, docs/boot-flash-recovery.md). The WeaverOS-only boot proved
 * that fpdoom's UMS9117 LCD code drives this panel fine after the stock
 * kernel has set up the hardware, as long as the panel is reset first. This
 * file is that code, cut down to the one panel this phone has and rewritten
 * for the UserImg blob:
 *
 *   - no .data/.bss (the blob is read-only): all state lives in the caller's
 *     heap block (WosLcd);
 *   - every wait is bounded (100 ms, counted in WosLcd.timeouts), so a stuck
 *     controller costs a frame, never the phone;
 *   - nothing here sleeps the task for long: init busy-waits ~0.5 s once,
 *     a frame is started and left to the LCDC's DMA, and the next present
 *     waits for it to finish.
 *
 * Panel: ST7789 (id 0x898966), 240x320, SPI1 at 0x70b00000, fpdoom
 * `--spi_mode 1`, 48 MHz, chip select 0, MADCTL 0. The stock kernel uses the
 * same physical addresses with VA == PA (its image holds them as literals),
 * and the DMA buffer is checked with the CPU's own translation (ATS1CPR).
 *
 * The stock LCD driver must not run while this owns the panel: host.c gates
 * the GUILCD flush and the ui_layer blit, and keeps the stock idle timer from
 * putting the panel to sleep. If stock wakes the panel anyway, host.c calls
 * wos_lcd_own_init again. */
#include <stdint.h>
#include <stddef.h>
#include "fw.h"
#include "lcd_own.h"

#define MEM4(a) (*(volatile uint32_t *)(a))
#define AHB_CR(x) MEM4(0x20e00000u + (x))
#define APB_CR(x) MEM4(0x402e0000u + (x))
#define GET_TICK ((uint32_t (*)(void))FW_SCI_GET_TICK)

#define SPI_BASE 0x70b00000u            /* SPI1 */
#define LCDC_BASE 0x20800000u           /* UMS9117 LCDC */
#define PANEL_RESET 0x402e160cu         /* fpdoom lcm_reset: +0x1000 set, +0x2000 clear */
#define LCD_HZ 48000000u
#define LCD_MARKER 0x00010203u            /* bg_color while WeaverOS owns the LCDC */
#define SPI_CLK 192000000u

typedef volatile struct {
    uint32_t txd, clkd, ctl0, ctl1;
    uint32_t ctl2, ctl3, ctl4, ctl5;
    uint32_t int_en, int_clr, int_raw, int_mask;
    uint32_t sts1, sts2, dspwait, sts3;
    uint32_t ctl6, sts4, fifo_rst, ctl7;
    uint32_t sts5, ctl8, ctl9, ctl10;
    uint32_t ctl11, ctl12, sts6, sts7;
    uint32_t sts8, sts9;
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
_Static_assert(offsetof(lcdc_t, img) == 0x20, "lcdc img");
_Static_assert(offsetof(lcdc_t, cap) == 0xe0, "lcdc cap");
_Static_assert(offsetof(lcdc_t, irq) == 0x110, "lcdc irq");
_Static_assert(offsetof(spi_t, ctl12) == 0x64, "spi ctl12");

#define SPI ((spi_t *)SPI_BASE)
#define LCDC ((lcdc_t *)LCDC_BASE)

static int waited_out(WosLcd *l, uint32_t t0) {
    if (GET_TICK() - t0 > 100u) { l->timeouts++; return 1; }
    return 0;
}
/* A frame is 240*320*17 bits: 27 ms at 48 MHz, longer if the bus runs
 * slower. Starting the next frame before the last one ended restarts the
 * panel write from the top (tearing), so wait generously for the end. */
#define FRAME_WAIT_MS 150u
/* This many late frames in a row = the controller is stuck, set it up again.
 * (3 was far too eager on the phone: every set-up resets the panel, which
 * showed as glitching, 2026-11-10.) */
#define STUCK_FRAMES 20u
static int frame_waited_out(WosLcd *l, uint32_t t0) {
    if (GET_TICK() - t0 > FRAME_WAIT_MS) { l->frame_timeouts++; return 1; }
    return 0;
}
#define WAIT(l, cond) do { uint32_t t0_ = GET_TICK(); \
    while (cond) if (waited_out((l), t0_)) break; } while (0)

static void wait_ms(uint32_t ms) {
    uint32_t t0 = GET_TICK();
    while (GET_TICK() - t0 < ms) __asm__ volatile("");
}

static void spin(unsigned n) {
    do __asm__ volatile(""); while (--n);
}

/* ---- SPI (fpdoom lcd_spi.h) ---------------------------------------- */

static void spi_set_chnl_len(unsigned v) {
    SPI->ctl0 = (SPI->ctl0 & ~(0x1fu << 2)) | (v & 0x1fu) << 2;
}
static void spi_set_mode(unsigned v) {
    SPI->ctl7 = (SPI->ctl7 & ~(7u << 3)) | v << 3;
}
static void spi_set_cd(unsigned data) {
    SPI->ctl8 = (SPI->ctl8 & ~(1u << 15)) | data << 15;
}
static void spi_set_tx_len(unsigned len, unsigned dummy) {
    uint32_t a = SPI->ctl8 & ~0x3ffu, b = SPI->ctl9 & ~0xffffu;
    SPI->ctl8 = a | dummy << 4 | len >> 16;
    SPI->ctl9 = b | (len & 0xffffu);
}
static void spi_wait_tx(WosLcd *l) {
    WAIT(l, !(SPI->int_raw & 1u << 8));  /* TX_END_IRQ */
    SPI->int_clr |= 1u << 8;
    WAIT(l, SPI->sts2 & 1u << 8);        /* BUSY */
    WAIT(l, !(SPI->sts2 & 1u << 7));     /* TXF_REAL_EMPTY */
}
/* idx 0 = command byte, 1 = data byte. */
static void spi_send(WosLcd *l, unsigned idx, unsigned v) {
    if (!idx) spi_set_cd(0);
    spi_set_tx_len(1, 0);
    SPI->ctl12 |= 2u;
    SPI->txd = v;
    spi_wait_tx(l);
    if (!idx) spi_set_cd(1);
}

static void spi_init(void) {
    APB_CR(0x1134) = 0x200;     /* SPI1 enable */
    MEM4(0x21500054u) = 3;      /* SPI1 clock: 192 MHz */
    spin(100);
    MEM4(0x71301004u) = 0x40;   /* SPI1 reset */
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
    SPI->ctl2 = (SPI->ctl2 & ~0x1fu) | 7u;  /* s3w read start */
    SPI->ctl1 |= 3u << 12;                  /* rx + tx */
    spi_set_cd(0);
    {   /* chip select 0, active */
        uint32_t t = SPI->ctl0 | 1u << 8;
        SPI->ctl0 = t & ~(1u << 8);
    }
    {
        unsigned clkd = SPI_CLK / (LCD_HZ << 1);
        if (clkd) clkd--;
        SPI->clkd = clkd;
    }
    spi_set_chnl_len(8);
    spi_set_mode(1);            /* --spi_mode 1 */
}

/* ---- Panel (fpdoom lcd_config.h: cmd8966_unknown + lcd_init) -------- */

#define C(cmd, n) (0x80u | (n)), (cmd)
#define D(ms) (0x40u | ((ms) >> 8 & 0x1fu)), ((ms) & 0xffu)
static const uint8_t panel_init[] = {
    C(0x11, 0), D(120),                         /* sleep out */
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
    C(0x29, 0), D(120),                         /* display on */
    C(0x36, 1), 0x00,                           /* MADCTL */
    C(0x2a, 4), 0, 0, (FW_LCD_W - 1) >> 8, (FW_LCD_W - 1) & 0xff,
    C(0x2b, 4), 0, 0, (FW_LCD_H - 1) >> 8, (FW_LCD_H - 1) & 0xff,
    C(0x2c, 0),
    0
};

static void panel_exec(WosLcd *l, const uint8_t *p) {
    for (;;) {
        uint32_t a = *p++, len;
        if (!a) break;
        len = a & 0x1fu;
        a >>= 5;
        if (a == 4) { spi_send(l, 0, *p++); a = 0; }
        if (a == 0) { while (len--) spi_send(l, 1, *p++); }
        else if (a == 2) { wait_ms(len << 8 | *p++); }
        else break;
    }
}

static void panel_reset(void) {
    unsigned m = 0;
    for (int i = 0; i < 3; i++) {
        MEM4(PANEL_RESET + (m << 12)) = 1;
        m ^= 1;
        wait_ms(20);
    }
}

/* ---- LCDC (fpdoom lcdc_init / sys_start_refresh) -------------------- */

static void lcdc_init(WosLcd *l) {
    AHB_CR(0x1000) = 0x800;     /* LCDC enable */
    AHB_CR(0x1004) = 2;         /* soft reset */
    wait_ms(10);
    AHB_CR(0x2004) = 2;
    LCDC->ctrl |= 1;
    LCDC->ctrl |= 2;            /* fmark mode */
    LCDC->ctrl &= ~4u;
    LCDC->bg_color = LCD_MARKER;   /* the image layer covers the panel: never shown */
    l->marker_ok = LCDC->bg_color == LCD_MARKER;
    LCDC->disp_size = FW_LCD_W | FW_LCD_H << 16;
    LCDC->lcm_start = 0;
    LCDC->lcm_size = FW_LCD_W | FW_LCD_H << 16;
    /* refresh init: SPI_TX_HLD_EN, data, RGB565 at 17-bit channel (mode 1) */
    SPI->ctl7 |= 0x80u;
    spi_set_cd(1);
    SPI->ctl7 |= 1u << 14;
    spi_set_chnl_len(17);
    LCDC->cap.ctrl |= 0x20u;
    LCDC->cap.ctrl = (LCDC->cap.ctrl & ~(3u << 6)) | 0u << 6;  /* to SPI */
    LCDC->ctrl &= ~(7u << 5);
    LCDC->cap.base_addr = (SPI_BASE + 0) >> 2;                  /* SPI TXD */
    LCDC->irq.en &= ~1u;        /* poll raw; never hand the stock ISR an IRQ */
    {
        uint32_t a = LCDC->img.ctrl;
        a &= ~2u;                               /* no colour key */
        a = (a & ~(15u << 4)) | 5u << 4;        /* RGB565 */
        a = (a & ~(3u << 8)) | 2u << 8;         /* little endian */
        LCDC->img.ctrl = a;
    }
    LCDC->img.pitch = FW_LCD_W;
    LCDC->img.size_xy = FW_LCD_W | FW_LCD_H << 16;
    LCDC->img.disp_xy = 0;
}

/* Wait for the frame started last time (bounded). */
static void wait_frame(WosLcd *l) {
    if (!l->busy) return;
    if (!(AHB_CR(0) & 0x800u)) { l->busy = 0; l->stuck = 1; return; }
    uint32_t t0 = GET_TICK();
    int late = 0;
    while ((LCDC->irq.raw & 1u) == 0)
        if (frame_waited_out(l, t0)) { late = 1; break; }
    LCDC->irq.clr |= 1u;
    l->busy = 0;
    /* Never enable the LCDC interrupt here: the stock kernel is alive and
     * its handler would take an interrupt it did not start. On the phone
     * that froze everything right after three late frames in a row
     * (strip "F66 T0/10 I2 R1", 2026-11-10). The raw bit latches with the
     * interrupt masked, so polling is enough. Only a long run of late
     * frames means the controller is stuck. */
    if (late) {
        if (++l->late_run >= STUCK_FRAMES) { l->late_run = 0; l->stuck = 1; }
    } else {
        l->late_run = 0;
    }
}

static void clean_dcache(const void *p, size_t n) {
    uintptr_t a = (uintptr_t)p & ~31u, e = (uintptr_t)p + n;
    for (; a < e; a += 32u)
        __asm__ volatile("mcr p15, 0, %0, c7, c10, 1" :: "r"(a) : "memory"); /* DCCMVAC */
    __asm__ volatile("dsb" ::: "memory");
}

static uint32_t va_to_pa(uint32_t va) {
    uint32_t par;
    __asm__ volatile("mcr p15, 0, %1, c7, c8, 0\n\t"
                     "isb\n\t"
                     "mrc p15, 0, %0, c7, c4, 0"
                     : "=r"(par) : "r"(va) : "memory");
    if (par & 1u) return 1u;
    if (par & 2u) return (par & 0xff000000u) | (va & 0x00ffffffu);
    return (par & 0xfffff000u) | (va & 0xfffu);
}

int wos_lcd_dma_ok(const void *buf, size_t n) {
    uint32_t s = (uint32_t)buf;
    if (s & 31u) return 0;
    for (uint32_t a = s & ~0xfffu; a < s + n; a += 0x1000u)
        if (va_to_pa(a) != a) return 0;
    return va_to_pa(s + n - 1u) == s + n - 1u;
}

int wos_lcd_own_init(WosLcd *l) {
    l->busy = 0;
    l->ready = 0;
    AHB_CR(0x1000) = 0x1000;    /* LCM enable */
    MEM4(0x20a00000u) = 0;      /* LCM_CR(0), fpdoom lcm_init */
    MEM4(0x20a00010u) = 1;
    MEM4(0x20a00014u) = 0xa50100u;
    panel_reset();
    spi_init();
    panel_exec(l, panel_init);
    lcdc_init(l);
    l->inits++;
    l->ready = 1;
    return 0;
}

/* Still our set-up? (stock ESD check / wake may have re-programmed it) */
static int intact(WosLcd *l) {
    if (!(AHB_CR(0) & 0x800u) || !(APB_CR(0x134) & 0x200u)) {
        l->fail_why = 5;
        return 0;
    }
    uint32_t why = 0;
    if (LCDC->cap.base_addr != (SPI_BASE >> 2)) why = 1;
    else if (!(SPI->ctl7 & 1u << 14)) why = 2;
    else if (l->marker_ok && LCDC->bg_color != LCD_MARKER) why = 3;
    if (!why) return 1;
    l->fail_why = why;
    l->fail_cap_base = LCDC->cap.base_addr;
    l->fail_ctl7 = SPI->ctl7;
    l->fail_bg = LCDC->bg_color;
    return 0;
}

/* Is the LCDC in WeaverOS's set-up right now? Reads two registers only, so
 * (after checking the LCDC clock gate), so any thread may ask (the blend gate does, for stock tasks other than the
 * UI task, which cannot reach the Host block). */
int wos_lcd_own_marked(void) {
    /* Never touch the LCDC while its bus clock is gated (bit 11 of the AHB
     * enable register, the bit lcdc_init sets through the +0x1000 alias). */
    if (!(AHB_CR(0) & 0x800u)) return 0;
    return LCDC->bg_color == LCD_MARKER && LCDC->cap.base_addr == (SPI_BASE >> 2);
}

uint16_t *wos_lcd_own_begin(WosLcd *l) {
    if (!l->ready || !l->dma) return NULL;
    wait_frame(l);
    if (l->stuck) l->fail_why = 4;
    if (l->stuck || !intact(l)) {
        l->stuck = 0;
        l->repairs++;
        (void)wos_lcd_own_init(l);
    }
    return l->dma;
}

void wos_lcd_own_commit(WosLcd *l) {
    uint16_t *dst = l->dma;
    if (!l->ready || !dst) return;
    /* page reset: re-send RAMWR at 8 bits, back to 17-bit RGB565 */
    WAIT(l, !(SPI->sts2 & 1u << 7));
    WAIT(l, SPI->sts2 & 1u << 8);
    SPI->ctl7 &= ~(1u << 14);
    spi_set_chnl_len(8);
    spi_send(l, 0, 0x2c);
    SPI->ctl7 |= 1u << 14;
    spi_set_chnl_len(17);
    clean_dcache(dst, FW_LCD_W * FW_LCD_H * 2u);
    LCDC->img.y_base_addr = (uint32_t)dst >> 2;
    LCDC->img.ctrl |= 1u;
    /* spi_refresh_next */
    WAIT(l, !(SPI->sts2 & 1u << 7));
    WAIT(l, SPI->sts2 & 1u << 8);
    spi_set_tx_len(FW_LCD_W * FW_LCD_H, 0);
    SPI->ctl12 |= 2u;
    LCDC->irq.clr |= 1u;
    LCDC->ctrl |= 8u;           /* start refresh */
    l->busy = 1;
    l->frames++;
}

void wos_lcd_own_present(WosLcd *l, const uint16_t *src) {
    uint16_t *dst = wos_lcd_own_begin(l);
    if (!dst || !src) return;
    for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) dst[i] = src[i];
    wos_lcd_own_commit(l);
}

/* Config registers only (no data, status or clear registers). */
static volatile uint32_t *const SPI_CFG[] = {
    (volatile uint32_t *)0x21500054u,   /* SPI1 clock select (spi_init sets 192 MHz) */
    &SPI->clkd, &SPI->ctl0, &SPI->ctl1, &SPI->ctl2, &SPI->ctl3, &SPI->ctl4, &SPI->ctl5,
    &SPI->int_en, &SPI->dspwait, &SPI->ctl6, &SPI->ctl7, &SPI->ctl8, &SPI->ctl9,
    &SPI->ctl10, &SPI->ctl11, &SPI->ctl12,
};
static volatile uint32_t *const LCDC_CFG[] = {
    &LCDC->ctrl, &LCDC->disp_size, &LCDC->lcm_start, &LCDC->lcm_size, &LCDC->bg_color,
    &LCDC->img.ctrl, &LCDC->img.y_base_addr, &LCDC->img.size_xy, &LCDC->img.pitch,
    &LCDC->img.disp_xy, &LCDC->cap.ctrl, &LCDC->cap.base_addr, &LCDC->cap.start_xy,
    &LCDC->cap.size_xy, &LCDC->cap.pitch, &LCDC->irq.en,
};
_Static_assert(sizeof SPI_CFG / sizeof SPI_CFG[0] <= 20, "spi save");
_Static_assert(sizeof LCDC_CFG / sizeof LCDC_CFG[0] <= 20, "lcdc save");

void wos_lcd_own_save(WosLcd *l) {
    AHB_CR(0x1000) = 0x800;
    APB_CR(0x1134) = 0x200;
    for (unsigned i = 0; i < sizeof SPI_CFG / sizeof SPI_CFG[0]; i++) l->spi_save[i] = *SPI_CFG[i];
    for (unsigned i = 0; i < sizeof LCDC_CFG / sizeof LCDC_CFG[0]; i++) l->lcdc_save[i] = *LCDC_CFG[i];
    l->saved = 1;
}

/* After wos_lcd_own_idle. LCDC ctrl goes back without its start bit. */
void wos_lcd_own_restore(WosLcd *l) {
    if (!l->saved) return;
    AHB_CR(0x1000) = 0x800;
    APB_CR(0x1134) = 0x200;
    for (unsigned i = 0; i < sizeof SPI_CFG / sizeof SPI_CFG[0]; i++) *SPI_CFG[i] = l->spi_save[i];
    for (unsigned i = 1; i < sizeof LCDC_CFG / sizeof LCDC_CFG[0]; i++) *LCDC_CFG[i] = l->lcdc_save[i];
    LCDC->ctrl = l->lcdc_save[0] & ~8u;
    LCDC->irq.clr |= 1u;
    l->ready = 0;
}

/* Let a frame in flight finish (before handing the panel back to stock). */
void wos_lcd_own_idle(WosLcd *l) {
    wait_frame(l);
}
