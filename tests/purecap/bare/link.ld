/* For programs which are the only thing running on QEMU's virt machine. */
ENTRY(_start)

SECTIONS
{
    . = 0x80000000;
    .text : { *(.text.start) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    __cap_relocs : {
        __start___cap_relocs = .;
        KEEP(*(__cap_relocs))
        __stop___cap_relocs = .;
    }
    .data.rel.ro : { *(.data.rel.ro .data.rel.ro.*) }
    .got : { *(.got) *(.got.plt) }
    .data : { *(.data .data.*) }

    /* The only thread uses these where they are. */
    .tdata : ALIGN(64) { __tls_start = .; *(.tdata .tdata.*) }
    .tbss : { *(.tbss .tbss.*) }
    . = ADDR(.tbss) + SIZEOF(.tbss);
    __tls_end = .;

    .bss : { *(.bss .bss.*) *(COMMON) }
    .stack (NOLOAD) : ALIGN(4096) {
        __stack_start = .;
        . += 1M;
        __stack_end = .;
    }
    .heap (NOLOAD) : ALIGN(4096) {
        __heap_start = .;
        . += 1M;
        __heap_end = .;
    }
}
