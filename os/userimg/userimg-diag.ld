/* Bisect image: the normal blob plus pager probes at fixed blob offsets. */
ENTRY(hook_ext_signal)

SECTIONS
{
    . = 0x88cdb000;
    .text : {
        KEEP(*(.vectors))
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.data.rel.ro .data.rel.ro.*)
    }
    .probe0 ALIGN(0x1000) : { KEEP(*(.probe0)) }
    .probe1 0x88cdb000 + 0x40000  : { KEEP(*(.probe1)) }
    .probe2 0x88cdb000 + 0x100000 : { KEEP(*(.probe2)) }
    .probe3 0x88cdb000 + 0x200000 : { KEEP(*(.probe3)) }
    .probe4 0x88cdb000 + 0x480000 : { KEEP(*(.probe4)) }
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) *(COMMON) }
    /DISCARD/ : {
        *(.comment)
        *(.note*)
        *(.ARM.exidx*)
        *(.ARM.extab*)
    }
}

ASSERT(SIZEOF(.data) == 0, "UserImg blob must have 0 size .data")
ASSERT(SIZEOF(.bss) == 0, "UserImg blob must have 0 size .bss")
ASSERT(. <= 0x88cdb000 + 0x4a5000, "blob larger than the UserImg partition allows")
