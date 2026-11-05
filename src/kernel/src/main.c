/*
 * itel IT9220 / Unisoc UMS9117 — our own kernel.
 *
 * Milestone 1: prove that a kernel we wrote ourselves can be loaded by the
 * stock BOOT1 and run in place of the vendor OS.
 *
 * BOOT1 hands over with SP = 0x800A0000 and jumps to 0x80E66000 with no
 * arguments and no return expected.  Everything else is ours to set up.
 */

#include "board.h"

/*
 * The TX-busy wait is bounded so that pointing this at the wrong UART
 * cannot hang the kernel: an absent or uninitialised port simply reads back
 * a status that never clears, and we time out and move on.
 */
static void uart_putc(u32 base, char c)
{
    u32 spin = 1000000u;

    while ((UART_STATUS(base) & UART_TX_BUSY) && spin--)
        ;
    UART_DATA(base) = (u32)(u8)c;
}

static void uart_puts(u32 base, const char *s)
{
    while (*s) {
        if (*s == '\n')
            uart_putc(base, '\r');
        uart_putc(base, *s++);
    }
}

static void uart_hex(u32 base, u32 v)
{
    static const char digits[] = "0123456789abcdef";
    char buf[11];
    int i;

    buf[0] = '0';
    buf[1] = 'x';
    for (i = 0; i < 8; i++)
        buf[2 + i] = digits[(v >> ((7 - i) * 4)) & 0xF];
    buf[10] = 0;
    uart_puts(base, buf);
}

/*
 * Read back the DHTB header of the image we were launched from.  If this
 * prints a sane magic and length we know BOOT1 loaded *our* container and
 * not something else.
 */
static void report_header(u32 base)
{
    const volatile u32 *hdr = (const volatile u32 *)DHTB_HEADER_ADDR;

    uart_puts(base, "dhtb magic = ");
    uart_hex(base, hdr[0]);
    uart_puts(base, "  version = ");
    uart_hex(base, hdr[1]);
    uart_puts(base, "  payload = ");
    uart_hex(base, hdr[12]);
    uart_puts(base, "\n");

    if (hdr[0] == DHTB_MAGIC)
        uart_puts(base, "  -> our own container was loaded\n");
    else
        uart_puts(base, "  -> unexpected magic!\n");
}

void kmain(u32 uart_base)
{
    uart_puts(uart_base, "\n");
    uart_puts(uart_base, "=====================================\n");
    uart_puts(uart_base, " itel IT9220 custom kernel\n");
    uart_puts(uart_base, " Unisoc UMS9117 / Cortex-A7\n");
    uart_puts(uart_base, "=====================================\n");

    uart_puts(uart_base, "entry     = ");
    uart_hex(uart_base, (u32)&kmain);
    uart_puts(uart_base, "\nuart base = ");
    uart_hex(uart_base, uart_base);
    uart_puts(uart_base, "\n");

    report_header(uart_base);

    uart_puts(uart_base, "hello from a kernel we wrote ourselves.\n");

    for (;;)
        __asm__ volatile("wfi");
}

/*
 * Reset entry lives in start.S.  It sets up the stack, clears .bss and calls
 * kmain().  BOOT1 jumps to 0x80E66000 with SP = 0x800A0000 already set.
 */

extern u32 __bss_start[];
extern u32 __bss_end[];

void zero_bss(void)
{
    u32 *p = __bss_start;
    while (p < __bss_end)
        *p++ = 0;
}
