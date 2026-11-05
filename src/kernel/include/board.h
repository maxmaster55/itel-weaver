/*
 * itel IT9220 / Unisoc UMS9117 — board definitions for our own kernel.
 *
 * Everything here was recovered by reverse engineering the stock bootloaders
 * (BOOT0 / BOOT1 / FDL1) — see docs/01-device-facts.md and
 * docs/03-modification-plan.md.
 */

#ifndef BOARD_H
#define BOARD_H

typedef unsigned char      u8;
typedef unsigned short     u16;
typedef unsigned int       u32;
typedef signed int         s32;
typedef unsigned long long u64;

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
 * Confirmed from the stock code:
 *
 *   FDL1 sub_8DE8:
 *       while ((MEMORY[0x7010000C] & 0xFF00) != 0) ;
 *       MEMORY[0x70100000] = byte;
 *
 * i.e. DATA at base+0x00 and STATUS at base+0x0C, with STATUS bit 0xFF00
 * meaning "transmitter busy".
 *
 * The UART base addresses come from the kernel's own lookup
 * (sub_200D0CC8 in sio.c):
 *
 *   port 0 -> 0x70000000
 *   port 1 -> 0x70100000
 *   port 2 -> 0x70200000
 *
 * BOOT1 — the last thing that runs before our kernel — prints through
 * 0x70000000, so UART0 is the phone's console port.
 */
#define UART0_BASE         0x70000000u
#define UART1_BASE         0x70100000u
#define UART2_BASE         0x70200000u

#define UART_DATA(base)    (*(volatile u32 *)((base) + 0x00u))
#define UART_STATUS(base)  (*(volatile u32 *)((base) + 0x0Cu))
#define UART_TX_BUSY       0xFF00u

/*
 * Which UART to print on.
 *
 * FDL1's console uses UART1 (0x70100000) — that is confirmed by an actual
 * code reference, sub_8DE8.  BOOT1 goes through a different (table driven)
 * path, so UART0 is a plausible alternative.
 *
 * The build system passes CONSOLE_UART_BASE in so that start.S and this
 * header cannot disagree.
 */
#ifndef CONSOLE_UART_BASE
#define CONSOLE_UART_BASE  UART1_BASE
#endif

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
