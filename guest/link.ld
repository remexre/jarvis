ENTRY(_start)
SECTIONS {
  . = 0x80000000;
  .text : { *(.text.start) *(.text*) }
  .rodata : { *(.rodata* .srodata*) }
  . = ALIGN(4096);
  .data : { *(.data* .sdata*) }
  .bss : { *(.bss* .sbss* COMMON) }
  . = ALIGN(16);
  __stack_bottom = .;
  . += 0x4000;
  __stack_top = .;
}
