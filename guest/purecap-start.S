# Entry for compiled purecap programs (guest/purecap-abi.c): enter capability
# mode, make a stack, fill in the capability globals, call main.
.section .text.start, "ax"
.globl _start
.option nocapmode
_start:
  ymodeswy
.option capmode
  auipc s0, 0                 # the infinite reset capability
  lly t0, __stack_bottom
  li t1, 0x4000
  ybndsw sp, t0, t1
  yadd sp, sp, t1
  lly t0, trap
  csrrw x0, mtvec, t0
  ymv a0, s0
  call init_globals
  call main
  # tohost: 1 is success, (code << 1 | 1) is failure
  slli a0, a0, 1
  ori a0, a0, 1
  lly t0, tohost
1:
  sw a0, 0(t0)
  sw x0, 4(t0)
  j 1b

# u32 probe(const volatile char *p): the cause a byte load through p raises.
.globl probe
probe:
  ymv t1, a0
  li a0, 0
  lbu x0, 0(t1)
probe_end:
  ret
.balign 4
trap:
  # Only probe() may trap. Its load is four bytes, just before probe_end.
  csrr a0, mcause
  csrrw t0, mepc, x0
  lly t2, probe_end
  addi t0, t0, 4
  beq t0, t2, 1f
  ori a0, a0, 64              # report the unexpected cause
  slli a0, a0, 1
  ori a0, a0, 1
  lly t0, tohost
2:
  sw a0, 0(t0)
  sw x0, 4(t0)
  j 2b
1:
  csrrw x0, mepc, t2
  mret

.section .tohost, "aw"
.balign 64
.globl tohost
tohost: .dword 0
.globl fromhost
fromhost: .dword 0
