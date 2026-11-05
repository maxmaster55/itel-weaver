/*
 * Linker script for the itel IT9220 custom kernel.
 *
 * BOOT1 copies the KERNEL_IMG partition to 0x80E65E00 and jumps to
 * 0x80E66000 (DHTB header is 0x200 bytes, code follows it).
 *
 * The link address of .text is therefore 0x80E66000 and everything we emit
 * must fit inside the partition.
 */

ENTRY(_start)

MEMORY
{
    KERNEL (rwx) : ORIGIN = 0x80E66000, LENGTH = 12M
}

SECTIONS
{
    . = 0x80E66000;

    .text : {
        KEEP(*(.text.boot))
        *(.text .text.*)
        *(.rodata .rodata.*)
        . = ALIGN(4);
    } > KERNEL

    .data : {
        . = ALIGN(4);
        *(.data .data.*)
        . = ALIGN(4);
    } > KERNEL

    .bss (NOLOAD) : {
        . = ALIGN(4);
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4);
        __bss_end = .;
    } > KERNEL

    /* Our own stack, 16 KiB, NOLOAD so it does not bloat the image. */
    .stack (NOLOAD) : {
        . = ALIGN(16);
        __stack_bottom = .;
        . += 16K;
        . = ALIGN(16);
        __stack_top = .;
    } > KERNEL

    /DISCARD/ : {
        *(.comment)
        *(.note*)
        *(.ARM.attributes)
    }
}
