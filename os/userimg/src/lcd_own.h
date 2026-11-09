/* WeaverOS's own panel path for the hosted build (lcd_own.c, docs/30). */
#ifndef WOS_LCD_OWN_H
#define WOS_LCD_OWN_H
#include <stdint.h>
#include <stddef.h>

typedef struct {
    uint16_t *dma;              /* 240x320 RGB565, 32-byte aligned, VA == PA */
    uint32_t ready, busy, irq_en, late_run;
    uint32_t inits, frames, timeouts, frame_timeouts;
} WosLcd;

int wos_lcd_dma_ok(const void *buf, size_t n);
int wos_lcd_own_init(WosLcd *l);
void wos_lcd_own_present(WosLcd *l, const uint16_t *src);
void wos_lcd_own_idle(WosLcd *l);

#endif
