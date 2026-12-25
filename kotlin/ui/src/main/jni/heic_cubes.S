// HLG and PQ to sRGB cubes of heic_colour.bin, read-only and private to the library.

    .section .rodata,"a",%progbits
    .global ml_heic_cubes
    .hidden ml_heic_cubes
    .type ml_heic_cubes,%object
    .balign 16
ml_heic_cubes:
    .incbin "heic_colour.bin"
    .size ml_heic_cubes,.-ml_heic_cubes

    .section .note.GNU-stack,"",%progbits
