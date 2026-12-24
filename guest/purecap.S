# Purecap program, in capability mode throughout. LLVM 18 does not know RVY, so
# the capability instructions are spelled out as .insn.
#
# It builds bounded pointers from the reset capability, chases a linked list of
# capabilities, calls through sealed entries, and checks that an out-of-bounds
# store, a forged pointer and a widened pointer are all refused.

.macro ybndswi rd, rs, imm9        # length must be exactly representable
  .insn i 0x7b, 5, \rd, \rs, (0xe00 | (\imm9)) - 0x1000
.endm
.macro ybndsw rd, rs, len
  .insn r 0x7b, 0, 0x1b, \rd, \rs, \len
.endm
.macro yaddrw rd, rs, addr
  .insn r 0x7b, 0, 0x0b, \rd, \rs, \addr
.endm
.macro yaddi rd, rs, imm
  .insn i 0x7b, 4, \rd, \rs, \imm
.endm
.macro ymv rd, rs
  .insn r 0x7b, 0, 0x03, \rd, \rs, x0
.endm
.macro ytagr rd, rs
  .insn r 0x7b, 0, 0x7a, \rd, \rs, x4
.endm
.macro ylenr rd, rs
  .insn r 0x7b, 0, 0x7a, \rd, \rs, x3
.endm
.macro ly rd, off, rs
  .insn i 0x7b, 1, \rd, \rs, \off
.endm
.macro sy rs2, off, rs1
  .insn s 0x7b, 2, \rs2, \off(\rs1)
.endm
.macro fail_unless_eq a, b, code
  li s11, \code
  beq \a, \b, 1f
  j fail
1:
.endm

.set NODES, 1024

.section .text.start, "ax"
.globl _start
_start:
#ifndef PURECAP_ONLY                     // such a hart resets into capability mode
  .insn r 0x7b, 0, 0x2b, x0, x0, x0      # ymodeswy: enter capability mode
#endif
  auipc s0, 0                            # s0: code and data, everything
  la t0, stack                           # an integer address
  yaddrw sp, s0, t0
  li t1, 4096
  ybndsw sp, sp, t1
  yaddi sp, sp, 2032
  la t0, nodes
  yaddrw s1, s0, t0
  li t1, NODES * 16
  ybndsw s1, s1, t1                      # s1: the node array
  ytagr t2, s1
  li t3, 1
  fail_unless_eq t2, t3, 1
  la t0, trap
  yaddrw t0, s0, t0
  csrrw x0, mtvec, t0

  # Link the nodes in a scattered order: next = (i * 5 + 1) % NODES, which
  # visits every node. Each holds a capability bounded to the next node.
  li t0, 0
2:
  slli t1, t0, 2
  add t1, t1, t0
  addi t1, t1, 1
  andi t1, t1, NODES - 1
  slli t2, t1, 4
  .insn r 0x7b, 0, 0x03, t3, s1, t2      # yadd t3, s1, t2
  ybndswi t3, t3, 16
  slli t2, t0, 4
  .insn r 0x7b, 0, 0x03, t4, s1, t2
  sy t3, 0, t4
  sw t0, 8(t4)
  addi t0, t0, 1
  li t1, NODES
  bne t0, t1, 2b

  li s2, 2000                            # rounds
3:
  ybndswi a0, s1, 16
  jal ra, walk                           # ra is a sealed entry
  li t0, NODES * (NODES - 1) / 2
  fail_unless_eq a0, t0, 2
  addi s2, s2, -1
  bnez s2, 3b

  # One byte past the end faults with the CHERI store cause.
  li s3, 0
  ybndswi t3, s1, 16
  sb x0, 16(t3)
  li t0, 34
  fail_unless_eq s3, t0, 3
  # A pointer copied as two integers has no tag, so it cannot be used.
  li s3, 0
  sy s1, 0, sp
  lw t0, 0(sp)
  sw t0, 0(sp)
  ly t3, 0, sp
  lw t0, 0(t3)
  li t0, 33
  fail_unless_eq s3, t0, 4
  # Bounds only shrink.
  ybndswi t3, s1, 16
  ybndswi t3, t3, 32
  ytagr t0, t3
  fail_unless_eq t0, x0, 5
  li s11, 0
fail:
  li t0, 0x10010000
  yaddrw t0, s0, t0
  sw s11, 0(t0)
4: j 4b

# a0: node. Returns the sum of all payloads.
walk:
  yaddi sp, sp, -16
  sy ra, 0, sp
  li t0, NODES
  li t1, 0
5:
  jal ra, payload
  add t1, t1, a1
  ly a0, 0, a0
  addi t0, t0, -1
  bnez t0, 5b
  mv a0, t1
  ly ra, 0, sp
  yaddi sp, sp, 16
  jalr x0, 0(ra)

payload:
  lw a1, 8(a0)
  jalr x0, 0(ra)

# Record the cause and step over the instruction.
.balign 4
trap:
  csrrw x0, mscratch, t6                 # keep t6
  csrrs s3, mcause, x0
  csrrs t6, mepc, x0
  yaddi t6, t6, 4
  csrrw x0, mepc, t6
  csrrs t6, mscratch, x0
  mret

.bss
.balign 4096
stack: .space 4096
nodes: .space NODES * 16
