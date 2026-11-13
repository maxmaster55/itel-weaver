ENTRY(_start)
SECTIONS
{
    . = 0x81000000;
    .text : {
        KEEP(*(.header))
        *(.text .text.*)
        *(.rodata .rodata.*)
        *(.data .data.*)
        . = ALIGN(8);
        KEEP(*(.payload))
        . = ALIGN(4);
    }
    _image_end = .;
    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss .bss.*) *(COMMON)
        __bss_end = .;
    }
    /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) *(.comment) *(.note*) }
}
ASSERT(_image_start == 0x81000000, "loader must start at 0x81000000")
ASSERT(_start == 0x81000200, "entry must be at +0x200")
