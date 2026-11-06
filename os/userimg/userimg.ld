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

    .data : {
        *(.data .data.*)
    }

    .bss : {
        *(.bss .bss.*)
        *(COMMON)
    }

    /DISCARD/ : {
        *(.comment)
        *(.note*)
        *(.ARM.exidx*)
        *(.ARM.extab*)
    }
}

ASSERT(SIZEOF(.data) == 0, "UserImg blob must have 0 size .data")
ASSERT(SIZEOF(.bss) == 0, "UserImg blob must have 0 size .bss")
