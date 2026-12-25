// A narrow C interface over the Sail RISC-V CHERI model, for lockstep tests.
// The state vector's word order is shared with src/state.rs.
#pragma once
#include <cstdint>

extern uint32_t oracle_ram_base;
extern uint32_t oracle_ram_size;
extern bool oracle_reservation_valid;
extern uint32_t oracle_reservation;

extern "C" {
extern bool oracle_trace;
/// Returns 0 on success, or 1 if the model rejects the configuration.
int oracle_init(const char *config_json, uint32_t ram_size);
uint32_t oracle_state_words();
void oracle_set(const uint32_t *words);
void oracle_get(uint32_t *words);
/// Direct pointers to the model's RAM bytes, valid to the end of the 16 MiB
/// block that holds `pa`, and to its (one byte each) tags.
uint8_t *oracle_ram(uint32_t pa);
uint8_t *oracle_tags();
/// One try_step + tick_clock. Returns 0, or 1 if the model threw.
int oracle_step();
}
