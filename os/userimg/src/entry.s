    .syntax unified
    .thumb

    .section .vectors, "ax", %progbits

    // Entry 0: +0x00 (0x88cdb000) ext_signal
    .org 0x00
    .globl hook_ext_signal
    .thumb_func
hook_ext_signal:
    b.w wos_entry_ext_signal
    nop
    nop
    nop
    nop
    nop
    nop

    // Entry 1: +0x10 (0x88cdb010) mmi_update
    .org 0x10
    .globl hook_mmi_update
    .thumb_func
hook_mmi_update:
    b.w wos_entry_mmi_update
    nop
    nop
    nop
    nop
    nop
    nop

    // Entry 2: +0x20 (0x88cdb020) lcd_gate
    .org 0x20
    .globl hook_lcd_gate
    .thumb_func
hook_lcd_gate:
    b.w wos_entry_lcd_gate
    nop
    nop
    nop
    nop
    nop
    nop

    .org 0x30

    // Assembly memset and memcpy to prevent GCC infinite self-recursion
    .globl memset
    .thumb_func
memset:
    cbz r2, 2f
    mov r3, r0
1:  strb r1, [r3], #1
    subs r2, r2, #1
    bne 1b
2:  bx lr

    .globl memcpy
    .thumb_func
memcpy:
    cbz r2, 2f
    mov r3, r0
1:  ldrb r12, [r1], #1
    strb r12, [r3], #1
    subs r2, r2, #1
    bne 1b
2:  bx lr
