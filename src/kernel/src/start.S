/*
 * Reset entry for the itel IT9220 custom kernel.
 *
 * BOOT1 loads the KERNEL_IMG partition at 0x80E65E00 and jumps to
 * 0x80E66000 (see sub_80001D7E / sub_80000070 in the stock BOOT1).
 *
 * On entry:
 *   SP = 0x800A0000   (set by BOOT1, "MOV SP, R2" with R2 = 0x800A0000)
 *   r0..r3, r12, lr  undefined
 *   no return expected
 *
 * We immediately switch to our own stack so we do not depend on whatever
 * BOOT1 left in its stack region.
 */

    .syntax unified
    .arm
    .section .text.boot, "ax"
    .global _start
    .type _start, %function

_start:
    /* Switch to our own stack (defined by the linker script). */
    ldr     sp, =__stack_top

    /* Clear .bss. */
    ldr     r0, =__bss_start
    ldr     r1, =__bss_end
0:
    cmp     r0, r1
    bhs     1f
    str     r0, [r0]
    add     r0, r0, #4
    b       0b
1:

    /* kmain(CONSOLE_UART_BASE) */
    ldr     r0, =CONSOLE_UART_BASE
    bl      kmain

    /* kmain never returns; if it somehow does, park the CPU. */
2:
    wfi
    b       2b

    .size _start, . - _start
