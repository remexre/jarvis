// Platform externs for the Sail RISC-V model, set up to describe the jarvis
// profile: one RAM region, 32-bit physical addresses, no MMIO.
#include "sail.h"
#include "rts.h"
#include "riscv_platform.h"
#include "riscv_prelude.h"
#include "riscv_callbacks.h"
#include "riscv_sail.h"
#include "oracle.h"
#include <cstdio>

uint32_t oracle_ram_base = 0x80000000;
uint32_t oracle_ram_size = 0;
bool oracle_reservation_valid = false;
uint32_t oracle_reservation = 0;

extern "C" {

unit load_reservation(sbits a) {
  oracle_reservation = (uint32_t)a.bits;
  oracle_reservation_valid = true;
  return UNIT;
}
bool match_reservation(sbits a) {
  return oracle_reservation_valid && oracle_reservation == a.bits;
}
unit cancel_reservation(unit) {
  oracle_reservation_valid = false;
  return UNIT;
}
bool valid_reservation(unit) { return oracle_reservation_valid; }

static sbits phys(uint64_t v) {
  sbits r;
  r.len = zphysaddrbits_len;
  r.bits = v;
  return r;
}
mach_bits plat_pma_count(unit) { return 1; }
sbits plat_pma_address(mach_bits) { return phys(oracle_ram_base); }
sbits plat_pma_size(mach_bits) { return phys(oracle_ram_size); }
mach_bits plat_pma_atomicSupport_int(mach_bits) { return 3; }
mach_bits plat_pma_reservability_int(mach_bits) { return 2; }
bool plat_pma_cacheable(mach_bits) { return true; }
bool plat_pma_coherent(mach_bits) { return true; }
bool plat_pma_executable(mach_bits) { return true; }
bool plat_pma_readable(mach_bits) { return true; }
bool plat_pma_writable(mach_bits) { return true; }
bool plat_pma_readIdempotent(mach_bits) { return true; }
bool plat_pma_writeIdempotent(mach_bits) { return true; }
bool plat_pma_relaxed(mach_bits) { return true; }
bool plat_pma_misalignmentCausesAccessFault(mach_bits) { return false; }
bool plat_pma_misalignmentCausesAlignmentFault(mach_bits) { return false; }
bool plat_pma_supportsCboZero(mach_bits) { return true; }
bool plat_pma_taggable(mach_bits) { return true; }
bool plat_pma_taggableAccessFaults(mach_bits) { return false; }

mach_bits sys_asid_bits(unit) { return 9; }
mach_bits sys_pa_bits(unit) { return 32; }
mach_bits sys_xcause_bits(unit) { return 6; }
mach_bits sys_medeleg_writable_bits(unit) { return 0x1f0000b3ffull; }
mach_bits sys_mideleg_writable_bits(unit) { return 0x222; }
mach_bits sys_force_countinhibit_bits(unit) { return 0; }
mach_bits sys_hpmevent_writable_bits(unit) { return 0; }
mach_bits sys_pmp_writable(unit) { return 0; }
bool sys_enable_pbmt(unit) { return false; }
bool sys_misa_x(unit) { return false; }
bool sys_writable_stip(unit) { return true; }
bool sys_enable_experimental_extensions(unit) { return true; }

mach_bits plat_get_16_random_bits(unit) { return 0; }
mach_bits plat_nmi_handler(unit) { return 0; }
mach_bits plat_htif_tohost(unit) { return 0; }
bool plat_enable_htif(unit) { return false; }
unit plat_term_write(mach_bits) { return UNIT; }
unit memea(mach_bits, sail_int) { return UNIT; }

unit print_string(sail_string a, sail_string b) {
  fprintf(stderr, "%s%s\n", a, b);
  return UNIT;
}
bool oracle_trace = false;
unit print_instr(sail_string s) {
  if (oracle_trace) fprintf(stderr, "%s\n", s);
  return UNIT;
}
unit print_step(unit) { return UNIT; }
unit print_platform(sail_string s) {
  if (oracle_trace) fprintf(stderr, "%s\n", s);
  return UNIT;
}
bool get_config_print_instr(unit) { return oracle_trace; }
bool get_config_print_platform(unit) { return oracle_trace; }
bool get_config_rvfi(unit) { return false; }
bool get_config_use_abi_names(unit) { return true; }

unit mem_write_callback(const char *, sbits, uint64_t, lbits) { return UNIT; }
unit mem_read_callback(const char *, sbits, uint64_t, lbits) { return UNIT; }
unit mem_tag_write_callback(sbits, bool) { return UNIT; }
unit mem_tag_read_callback(sbits, bool) { return UNIT; }
unit mem_exception_callback(sbits, uint64_t) { return UNIT; }
unit xreg_full_write_callback(const_sail_string, unsigned, sbits) { return UNIT; }
unit freg_write_callback(unsigned, sbits) { return UNIT; }
unit csr_full_write_callback(const_sail_string, unsigned, sbits) { return UNIT; }
unit csr_full_read_callback(const_sail_string, unsigned, sbits) { return UNIT; }
unit vreg_write_callback(unsigned, lbits) { return UNIT; }
unit pc_write_callback(sbits) { return UNIT; }
unit trap_callback(unit) { return UNIT; }
}
