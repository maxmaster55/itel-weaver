/* WeaverOS's own panel path for the hosted build (lcd_own.c, docs/calls-and-sms.md). */
#ifndef WOS_LCD_OWN_H
#define WOS_LCD_OWN_H
#include <stdint.h>
#include <stddef.h>

typedef struct {
    uint16_t *dma;              /* 240x320 RGB565, 32-byte aligned, VA == PA */
    uint32_t ready, busy, stuck, late_run;
    uint32_t inits, frames, timeouts, frame_timeouts;
    /* Self-repair: our LCDC set-up carries a marker in bg_color. If anything
     * else (stock ESD check, stock wake) re-programs the LCDC or the SPI,
     * the marker or the routing is gone and the next frame re-inits. */
    uint32_t marker_ok, repairs;
    /* What the last failed check saw (for the debug link): 1 routing,
     * 2 SPI mode, 3 marker, 4 stuck; and the registers at that moment. */
    uint32_t fail_why, fail_cap_base, fail_ctl7, fail_bg;
    /* Stock's SPI1/LCDC set-up, saved before the first init and put back on
     * hand-back so stock's own driver finds its registers again. */
    uint32_t saved;
    uint32_t spi_save[20];
    uint32_t lcdc_save[20];
} WosLcd;

int wos_lcd_dma_ok(const void *buf, size_t n);
int wos_lcd_own_init(WosLcd *l);
void wos_lcd_own_present(WosLcd *l, const uint16_t *src);
void wos_lcd_own_idle(WosLcd *l);
/* present in two halves, so the caller can draw over the frame:
 * begin waits for the previous frame and returns the DMA buffer (NULL if
 * not ready), commit starts the transfer. */
uint16_t *wos_lcd_own_begin(WosLcd *l);
void wos_lcd_own_commit(WosLcd *l);
int wos_lcd_own_marked(void);
void wos_lcd_own_save(WosLcd *l);
void wos_lcd_own_restore(WosLcd *l);

#endif
