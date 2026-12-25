#include "sail.h"
#include "rts.h"
#include "sail_config.h"
#include "sail_failure.h"
#include "riscv_sail.h"
#include "oracle.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iterator>
#include <type_traits>

extern "C" {
extern struct zexception *current_exception;
extern bool have_exception;

// Private to rts.c, but with external linkage: the model's sparse memory.
struct block { uint64_t block_id; uint8_t *mem; struct block *next; };
struct tag_block { uint64_t block_id; bool *mem; struct tag_block *next; };
extern struct block *sail_memory;
extern struct tag_block *sail_tags;
}

static zCapability *const xregs[31] = {
    &zx1,  &zx2,  &zx3,  &zx4,  &zx5,  &zx6,  &zx7,  &zx8,  &zx9,  &zx10, &zx11,
    &zx12, &zx13, &zx14, &zx15, &zx16, &zx17, &zx18, &zx19, &zx20, &zx21, &zx22,
    &zx23, &zx24, &zx25, &zx26, &zx27, &zx28, &zx29, &zx30, &zx31};

static zCapability to_cap(uint32_t addr, uint32_t meta, uint32_t tag) {
  lbits v;
  CREATE(lbits)(&v);
  CONVERT_OF(lbits, fbits)(&v, (uint64_t)meta << 32 | addr, 64, true);
  zCapability c = zbitsToCap(tag != 0, v);
  KILL(lbits)(&v);
  return c;
}

// Visits every word of the state vector, in the shared order.
struct Setter {
  const uint32_t *p;
  uint32_t next() { return *p++; }
  void word(uint64_t &r) { r = next(); }
  void word(sbits &r) { r.len = 32; r.bits = next(); }
  void dword(uint64_t &r) { uint64_t lo = next(); r = lo | (uint64_t)next() << 32; }
  void cap(zCapability &c) {
    uint32_t a = next(), m = next(), t = next();
    c = to_cap(a, m, t);
  }
  void pcc() {
    cap(zPCC);
    znextPCC = zPCC;
    zPC.len = 32;
    zPC.bits = zPCC.zaddress.bits;
    znextPC = zPC;
  }
  void priv() {
    uint32_t p = next();
    ztrue_cur_privilege = p == 0 ? zUser : p == 1 ? zSupervisor : zMachine;
  }
  void reservation() { oracle_reservation_valid = next() != 0; oracle_reservation = next(); }
};
// Encoding metadata is most of the cost of reading the state, and few registers
// change in a step. So keep each one's last encoding with the exact value it
// came from, address and padding included: a stale hit is impossible.
struct Encoded { zCapability from; uint32_t meta; bool valid; };
static Encoded encoded[64];
struct Getter {
  uint32_t *p;
  Encoded *slot = encoded;
  void put(uint64_t v) { *p++ = (uint32_t)v; }
  void word(uint64_t &r) { put(r); }
  void word(sbits &r) { put(r.bits); }
  void dword(uint64_t &r) { put(r); put(r >> 32); }
  void cap(zCapability &c) {
    static_assert(std::is_trivially_copyable_v<zCapability>, "compared as bytes");
    put(c.zaddress.bits);
    if (slot == std::end(encoded)) abort();
    if (!slot->valid || memcmp(&slot->from, &c, sizeof c) != 0) {
      slot->meta = zcapToMetadataBits(c).bits;
      memcpy(&slot->from, &c, sizeof c);
      slot->valid = true;
    }
    put(slot++->meta);
    put(c.ztag);
  }
  void pcc() {
    // The model keeps the pc apart from PCC's own address.
    put(zPC.bits);
    put(zcapToMetadataBits(zPCC).bits);
    put(zPCC.ztag);
  }
  void priv() {
    put(ztrue_cur_privilege == zUser ? 0 : ztrue_cur_privilege == zSupervisor ? 1 : 3);
  }
  void reservation() {
    put(oracle_reservation_valid);
    put(oracle_reservation_valid ? oracle_reservation : 0);
  }
};
struct Counter {
  uint32_t n = 0;
  template <class T> void word(T &) { n++; }
  template <class T> void dword(T &) { n += 2; }
  void cap(zCapability &) { n += 3; }
  void pcc() { n += 3; }
  void priv() { n++; }
  void reservation() { n += 2; }
};

template <class V> static void visit(V &v) {
  for (auto r : xregs) v.cap(*r);
  v.pcc();
  v.priv();
  v.dword(zmstatus.zbits);
  v.dword(zmedeleg.zbits);
  v.word(zmideleg.zbits);
  v.word(zmie.zbits);
  v.word(zmip.zbits);
  v.cap(zmtvec_y);
  v.cap(zmscratch_y);
  v.cap(zmepc_y);
  v.word(zmcause.zbits);
  v.word(zmtval);
  v.cap(zmtidc);
  v.dword(zmenvcfg.zbits);
  v.word(zmcounteren.zbits);
  v.word(zmcountinhibit.zbits);
  v.dword(zmcycle);
  v.dword(zminstret);
  v.cap(zstvec_y);
  v.cap(zsscratch_y);
  v.cap(zsepc_y);
  v.word(zscause.zbits);
  v.word(zstval);
  v.cap(zstidc);
  v.word(zsenvcfg.zbits);
  v.word(zscounteren.zbits);
  v.word(zsatp);
  v.dword(zstimecmp);
  v.cap(zutidc);
  v.cap(zddc);
  v.dword(zmtime);
  v.dword(zmtimecmp);
  v.reservation();
}

extern "C" {

int oracle_init(const char *config_json, uint32_t ram_size) {
  oracle_ram_size = ram_size;
  sail_config_set_string(config_json);
  sail_set_abstract_xlen();
  sail_set_abstract_ext_d_supported();
  model_init();
  if (!zconfig_is_valid(UNIT)) return 1;
  zinit_model("");
  return have_exception;
}

uint32_t oracle_state_words() {
  Counter c;
  visit(c);
  return c.n;
}

void oracle_set(const uint32_t *words) {
  Setter s{words};
  visit(s);
  zhart_state.kind = Kind_zHART_ACTIVE;
  zhart_state.variants.zHART_ACTIVE = UNIT;
}

void oracle_get(uint32_t *words) {
  Getter g{words};
  visit(g);
}

uint8_t *oracle_ram(uint32_t pa) {
  uint64_t id = pa & ~0xffffffull;
  write_mem(pa, read_mem(pa));
  for (block *b = sail_memory; b; b = b->next)
    if (b->block_id == id) return b->mem + (pa & 0xffffff);
  return nullptr;
}

uint8_t *oracle_tags() {
  static_assert(sizeof(bool) == 1, "tags are viewed as bytes");
  uint64_t first = oracle_ram_base >> 3;
  write_tag_bool(first, read_tag_bool(first));
  for (tag_block *b = sail_tags; b; b = b->next)
    if (b->block_id == (first & ~0xffffffull)) return (uint8_t *)b->mem + (first & 0xffffff);
  return nullptr;
}

int oracle_step() {
  // The model has a TLB of its own. Empty it, so that every access walks the
  // page table as it is now.
  zreset_TLB(UNIT);
  sail_int n;
  CREATE(sail_int)(&n);
  CONVERT_OF(sail_int, mach_int)(&n, 0);
  ztry_step(n, false);
  KILL(sail_int)(&n);
  if (have_exception) {
    have_exception = false;
    return 1;
  }
  ztick_clock(UNIT);
  return 0;
}
}
