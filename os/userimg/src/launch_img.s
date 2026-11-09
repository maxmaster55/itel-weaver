    .syntax unified
    .arch armv7-a
    // The standalone RAM build of WeaverOS (os/phone, STANDALONE=1), embedded
    // read-only in the UserImg blob. The launcher (launch.c) stages it.
    .section .rodata.wos_ram_image, "a", %progbits
    .balign 4
    .globl wos_ram_image
wos_ram_image:
    .incbin "weaveros-ram.bin"   // found via -I <dir> at build time
    .globl wos_ram_image_end
wos_ram_image_end:
    .balign 4

    // Hand-off code. launch.c copies these bytes into an identity-mapped
    // RAM block and calls them in ARM state, so the code is position
    // independent (pc-relative branches only) and uses no stack and no
    // memory other than the two copies.
    //   r0 = staged image (identity mapped), r1 = load address, r2 = bytes
    // Never returns: it ends by jumping to load address + 0x200.
    .section .rodata.wos_handoff, "a", %progbits
    .balign 32
    .arm
    .globl wos_handoff_code
wos_handoff_code:
    cpsid   aif                     // nothing stock may run again
    mov     r4, r0
    mov     r5, r1
    mov     r6, r2
    bl      9f                      // clean+invalidate all data caches
    mrc     p15, 0, r0, c1, c0, 0   // SCTLR
    bic     r0, r0, #0x5            // M (MMU), C (data cache)
    bic     r0, r0, #0x1000         // I (instruction cache)
    bic     r0, r0, #0x800          // Z (branch prediction)
    bic     r0, r0, #0x30000000     // TRE, AFE: RAM-mode descriptors are plain
    bic     r0, r0, #0x2000         // V: low vectors (VBAR, set to 0 below)
    dsb
    mcr     p15, 0, r0, c1, c0, 0
    isb                             // runs on at the same (identity) address
    bl      9f                      // nothing dirty may be left behind
    mov     r0, #0
    mcr     p15, 0, r0, c7, c5, 0   // ICIALLU
    mcr     p15, 0, r0, c7, c5, 6   // BPIALL
    mcr     p15, 0, r0, c8, c7, 0   // TLBIALL
    mcr     p15, 0, r0, c2, c0, 2   // TTBCR = 0: TTBR0 only, short format,
                                    // as the RAM build expects after FDL
    mcr     p15, 0, r0, c12, c0, 0  // VBAR = 0: never vector into dead stock code
    dsb
    isb
    mov     r7, r5                  // load address, kept for the jump
    cmp     r5, r4
    bls     2f
    add     r4, r4, r6              // destination above source: copy down
    add     r5, r5, r6
1:  ldr     r0, [r4, #-4]!
    str     r0, [r5, #-4]!
    subs    r6, r6, #4
    bne     1b
    b       3f
2:  ldr     r0, [r4], #4            // destination below source: copy up
    str     r0, [r5], #4
    subs    r6, r6, #4
    bne     2b
3:  dsb
    mov     r0, #0
    mcr     p15, 0, r0, c7, c5, 0   // ICIALLU
    dsb
    isb
    add     r3, r7, #0x200          // ARM entry after the DHTB header
    bx      r3

    // Clean and invalidate every data/unified cache level up to the point
    // of coherency, by set/way (ARMv7 ARM B4.2.1). Uses r0-r3, r8-r12.
9:  dsb
    mrc     p15, 1, r0, c0, c0, 1   // CLIDR
    ands    r3, r0, #0x7000000
    mov     r3, r3, lsr #23         // LoC * 2
    beq     15f
    mov     r10, #0                 // level * 2
10: add     r2, r10, r10, lsr #1
    mov     r1, r0, lsr r2
    and     r1, r1, #7              // cache type at this level
    cmp     r1, #2
    blt     14f                     // no data cache here
    mcr     p15, 2, r10, c0, c0, 0  // CSSELR
    isb
    mrc     p15, 1, r1, c0, c0, 0   // CCSIDR
    and     r2, r1, #7
    add     r2, r2, #4              // log2(line bytes)
    movw    r12, #0x3ff
    ands    r12, r12, r1, lsr #3    // ways - 1
    clz     r8, r12                 // way shift
    movw    r9, #0x7fff
    ands    r9, r9, r1, lsr #13     // sets - 1
11: mov     r11, r12                // way counter
12: orr     r1, r10, r11, lsl r8
    orr     r1, r1, r9, lsl r2
    mcr     p15, 0, r1, c7, c14, 2  // DCCISW
    subs    r11, r11, #1
    bge     12b
    subs    r9, r9, #1
    bge     11b
14: add     r10, r10, #2
    cmp     r3, r10
    bgt     10b
15: mov     r10, #0
    mcr     p15, 2, r10, c0, c0, 0  // back to level 1
    dsb
    isb
    bx      lr
    .globl wos_handoff_code_end
wos_handoff_code_end:
    .balign 4
