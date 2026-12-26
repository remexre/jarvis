//! RV32Y hart for jarvis: the profile in docs/isa-profile.md, in software.
//!
//! The crate has no dependencies and no unsafe code, and builds for native
//! targets and `wasm32-unknown-unknown` alike.
#![forbid(unsafe_code)]

pub mod boot;
pub mod bus;
pub mod cap;
pub mod console;
pub mod cpu;
pub mod csr;
pub mod decode;
pub mod disk;
pub mod elf;
mod exec;
pub mod fdt;
pub mod jit;
pub mod jsport;
pub mod mmu;
pub mod p9;
pub mod plic;
pub mod profile;
pub mod rvc;
pub mod uart;
pub mod virtio;
mod wasm;

pub use bus::{Board, Bus, Clint, Ram};
pub use cap::{Cap, CapExt, CapFmt};
pub use cpu::{Config, Cpu, Priv};
