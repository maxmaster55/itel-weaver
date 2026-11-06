    .syntax unified
    // The standalone RAM build of WeaverOS (os/phone, STANDALONE=1), embedded
    // read-only in the UserImg blob. The launcher copies it to its load address.
    .section .rodata.wos_ram_image, "a", %progbits
    .balign 4
    .globl wos_ram_image
wos_ram_image:
    .incbin "weaveros-ram.bin"   // found via -I <dir> at build time
    .globl wos_ram_image_end
wos_ram_image_end:
    .balign 4
