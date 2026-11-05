/*
 * itel IT9220 / Unisoc UMS9117 — board definitions for our own kernel.
 *
 * Everything here was recovered by reverse engineering the stock bootloaders
 * (BOOT0 / BOOT1 / FDL1) — see docs/01-device-facts.md and
 * docs/03-modification-plan.md.
 */

#ifndef BOARD_H
#define BOARD_H

/*
 * Boot contract with BOOT1 (verified in sub_80001D7E):
 *
 *   BOOT1 copies the whole KERNEL_IMG partition to  0x80E65E00
 *   and jumps to                                0x80E66000
 *
 * The first 0x200 bytes of the partition are the DHTB container header, so
 * the code itself starts exactly at the entry address.
 */
#define KERNEL_LOAD_ADDR   0x80E65E00u
#define KERNEL_ENTRY_ADDR  0x80E66000u

/*
 * BOOT1 stages the DHTB header here before validating it
 * (MEMORY[0x80145D70] == 0x42544844, MEMORY[0x80145D74] == 1,
 *  MEMORY[0x80145DA0] == payload length).
 */
#define DHTB_HEADER_ADDR   0x80145D70u

/* BOOT1 hands control over with SP = 0x800A0000 (see MOV SP, R2 in BOOT1). */
#define BOOT1_STACK_TOP    0x800A0000u

/* DHTB container fields, as BOOT1 reads them. */
#define DHTB_MAGIC         0x42544844u   /* "DHTB" */
#define DHTB_VERSION       1u

/*
 * UART.
 *
 * The stock putchar (FDL1 sub_6C9E, BOOT1 sub_80001F7E) does:
 *
 *     reg = *(u32 **)*(u32 *)(device_struct + 32);
 *     while (reg[3] & 0xFF00) ;      // wait for TX not busy
 *     *reg = ch;                      // write the byte
 *     while (reg[3] & 0xFF00) ;
 *
 * i.e. DATA at reg+0x00 and STATUS at reg+0x0C, with STATUS bit 0xFF00
 * meaning "transmitter busy".
 *
 * FDL1's default port configuration (sub_7A90) programs five 0x100-spaced
 * blocks at 0x30000300 .. 0x30000700, each with CTRL = 0x6A210301 and
 * STATUS = 0x80000008.  That layout matches the putchar access pattern with
 * the register block starting at CTRL-4, i.e. DATA at +0x04 and STATUS at
 * +0x10.
 *
 * The base below is the best candidate from static analysis.  If the console
 * stays silent, try the next port: the five blocks are 0x100 apart.
 */
#define UART0_BASE         0x30000300u
#define UART1_BASE         0x30000400u
#define UART2_BASE         0x30000500u
#define UART3_BASE         0x30000600u
#define UART4_BASE         0x30000700u

#define UART_DATA(base)    (*(volatile u32 *)((base) + 0x00u))
#define UART_STATUS(base)  (*(volatile u32 *)((base) + 0x0Cu))

/* ADI (Analog Device Interface) — slow register bus, used by the bootloaders. */
#define ADI_BASE           0x40600000u
#define ADI_ADDR           (*(volatile u32 *)(ADI_BASE + 0x28u))
#define ADI_DATA           (*(volatile u32 *)(ADI_BASE + 0x2Cu))
#define ADI_STATUS         (*(volatile u32 *)(ADI_BASE + 0x30u))
#define ADI_STATUS_BUSY    0x800u

/* Pin / strap configuration block (read by BOOT0 sub_80001972). */
#define PINMUX_BASE        0x40250000u

/* Clocks and pin mux used during boot. */
#define CLOCK_PINMUX_BASE  0x402E0000u

#endif /* BOARD_H */
