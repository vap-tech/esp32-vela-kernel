ENTRY(_start)
PHDRS {
  code PT_LOAD FLAGS(5);
  data PT_LOAD FLAGS(6);
  dynamic PT_DYNAMIC FLAGS(6);
  abi PT_NOTE FLAGS(4);
}
SECTIONS {
  . = 0;
  .text : {
    KEEP(*(.text.entry))
    *(.text .text.*)
    *(.rodata .rodata.* .srodata .srodata.*)
  } :code
  .note.vela : ALIGN(4) { KEEP(*(.note.vela)) } :code :abi
  .rela.dyn : { *(.rela.dyn .rela.*) } :code
  .dynsym : { *(.dynsym) } :code
  .dynstr : { *(.dynstr) } :code
  .gnu.hash : { *(.gnu.hash) } :code
  .hash : { *(.hash) } :code
  . = (. <= 0x1000)  ? 0x1000  :
      (. <= 0x2000)  ? 0x2000  :
      (. <= 0x4000)  ? 0x4000  :
      (. <= 0x8000)  ? 0x8000  :
      (. <= 0x10000) ? 0x10000 :
      (. <= 0x20000) ? 0x20000 :
      (. <= 0x40000) ? 0x40000 :
      (. <= 0x80000) ? 0x80000 : 0x100000;
  .data : {
    *(.data .data.* .data.rel.ro .data.rel.ro.* .sdata .sdata.* .got .got.*)
  } :data
  .dynamic : { *(.dynamic) } :data :dynamic
  .bss : { *(.bss .bss.* .sbss .sbss.* COMMON) } :data
  ASSERT(. <= (DEFINED(__vela_image_limit) ? __vela_image_limit : 0xffffffff), "service exceeds reserved PIE allocation")
  /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
