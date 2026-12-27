# Assembly by hand, with the capability instructions.
	.section .rodata
msg:	.asciz "asm\n"
	.text
	.globl add64
	.type add64, @function
add64:	add	a0, a0, a2
	sltu	a4, a0, a2
	add	a1, a1, a3
	add	a1, a1, a4
	ret
	.size add64, . - add64
	.macro twice r
	slli	\r, \r, 1
	.endm
	.globl f
f:	li	a1, 0x12345678
	beqz	a0, 1f
	twice	a0
	bltu	a0, a1, f
1:	ret
	.data
	.align 4
table:	.word 1, 2, 3
	.byte 0xff
	.fill 5, 2, 7
