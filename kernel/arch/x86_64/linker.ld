/* One segment per permission set, so the loader can enforce W^X. */
ENTRY(_start)

PHDRS
{
    text   PT_LOAD FLAGS(5); /* r-x */
    rodata PT_LOAD FLAGS(4); /* r-- */
    data   PT_LOAD FLAGS(6); /* rw- */
    stack  PT_LOAD FLAGS(6); /* rw- */
}

SECTIONS
{
    . = 0xFFFFFFFF80000000;

    .text : ALIGN(4096) {
        *(.text.entry)
        *(.text .text.*)
    } :text

    .rodata : ALIGN(4096) { *(.rodata .rodata.*) } :rodata

    .data : ALIGN(4096) {
        *(.data .data.*)
        *(.got .got.*)
    } :data

    .bss : {
        *(.bss .bss.*)
        *(COMMON)
    } :data

    /* An unmapped page: overflowing the stack faults instead of silently
       corrupting .bss. */
    . = ALIGN(4096);
    __stack_guard = .;
    . += 4096;

    .stack (NOLOAD) : ALIGN(4096) {
        . += 64K;
        __stack_top = .;
    } :stack

    /DISCARD/ : {
        *(.eh_frame .eh_frame_hdr)
        *(.note .note.*)
        *(.comment)
    }
}
