//! What instructions do to registers and memory, for write.rs.

use crate::cap::{self, perm};
use crate::decode::{Kind, Op};
use crate::wasm::Mem;

/// A set of registers.
pub type Regs = u32;
pub fn bit(r: usize) -> Regs {
    // x0, and what stands for it as a destination, are in no set.
    if r == 0 || r > 31 { 0 } else { 1 << r }
}
pub fn each(set: Regs) -> impl Iterator<Item = usize> {
    (1..32).filter(move |r| set >> r & 1 != 0)
}

/// What the kinds of instruction do to registers.
pub struct Uses {
    /// Registers whose address or integer it needs in a local.
    pub addr: Regs,
    /// Those that it needs all of.
    pub full: Regs,
    /// Those that it accesses memory through, or moves.
    pub base: Regs,
    /// Those that the interpreter needs in memory if it does the instruction.
    pub one: Regs,
    /// The register that it writes, and whether it only ever gets an integer.
    pub def: Regs,
    pub int: bool,
}

/// Those of `Kind::Rvy` that have a quick way too.
#[derive(Clone, Copy, PartialEq)]
pub enum Quick {
    /// YBNDSWI to a length for which bounds are always exact.
    Bounds(u32),
    /// YADDRW, YEQ, YBASER, YLENR
    Addr,
    Eq,
    Base,
    Len,
}
pub fn quick(op: &Op) -> Option<Quick> {
    let insn = op.imm;
    if op.kind != Kind::Rvy || op.rd() == 0 || op.rs1() == 0 {
        return None;
    }
    if insn >> 12 & 7 == 5 {
        let len = cap::ybndswi_len(insn >> 20 & 0x1ff);
        return Some(Quick::Bounds(len)).filter(|_| insn >> 29 == 7 && len < 512);
    }
    match (insn >> 25, op.rs2()) {
        (0b0001011, _) => Some(Quick::Addr),
        (0b0000110, _) => Some(Quick::Eq),
        (0b1111010, 0) => Some(Quick::Base),
        (0b1111010, 3) => Some(Quick::Len),
        _ => None,
    }
}

/// What a load or a store does.
pub struct Access {
    pub load: bool,
    pub size: u32,
    pub m: Mem,
    /// The permissions that it takes to be a plain one.
    pub need: u32,
}
pub fn access(op: &Op) -> Option<Access> {
    use Kind::*;
    let (load, size, m) = match op.kind {
        Lb => (true, 1, Mem::I32Load8S),
        Lh => (true, 2, Mem::I32Load16S),
        Lw => (true, 4, Mem::I32Load),
        Lbu => (true, 1, Mem::I32Load8U),
        Lhu => (true, 2, Mem::I32Load16U),
        Ly => (true, 8, Mem::I64Load),
        Sb => (false, 1, Mem::I32Store8),
        Sh => (false, 2, Mem::I32Store16),
        Sw => (false, 4, Mem::I32Store),
        Sy => (false, 8, Mem::I64Store),
        _ => return None,
    };
    let need = match (load, size) {
        (true, 8) => perm::R | perm::C | perm::LM,
        (true, _) => perm::R,
        (false, 8) => perm::W | perm::C,
        _ => perm::W,
    };
    Some(Access { load, size, m, need })
}

/// Accesses near each other through the same register, which are checked together, and
/// arithmetic between them.
pub struct Group {
    /// How many instructions.
    pub n: usize,
    /// The lowest offset, which is aligned if everything is, and how many bytes from there.
    pub low: u32,
    pub range: u32,
    /// The largest access.
    pub size: u32,
    pub load: bool,
    pub need: u32,
}
impl Group {
    /// The group that starts with the first instruction, if that is an access.
    pub fn new(ops: &[(Op, u32)]) -> Option<Group> {
        let base = ops[0].0.rs1();
        let load = access(&ops[0].0)?.load;
        let mut list: Vec<(u32, u32)> = vec![];
        let mut good = None;
        for (i, (op, _)) in ops.iter().enumerate() {
            if let Some(a) = access(op) {
                if op.rs1() != base || a.load != load {
                    break;
                }
                list.push((op.imm, a.size));
                let &(at, size) = list.iter().max_by_key(|a| a.1).unwrap();
                if list.iter().any(|a| a.0.wrapping_sub(at) & (a.1 - 1) != 0) {
                    break;
                }
                let low = list.iter().map(|a| a.0 as i32).min().unwrap() as u32;
                let low = low.wrapping_sub(low.wrapping_sub(at) & (size - 1));
                let range = list.iter().map(|a| a.0.wrapping_sub(low) + a.1).max().unwrap();
                if range > 2048 {
                    break;
                }
                let need = good.as_ref().map_or(0, |g: &Group| g.need) | a.need;
                if i > 0 {
                    good = Some(Group { n: i + 1, low, range, size, load, need });
                } else {
                    good = Some(Group { n: 0, low, range, size, load, need });
                }
            } else if op.kind < Kind::Addi && op.kind != Kind::Li || op.kind > Kind::MulDiv {
                break;
            }
            if uses(op).def & bit(base) != 0 {
                break;
            }
        }
        good.filter(|g| g.n > 0)
    }
}

pub fn uses(op: &Op) -> Uses {
    use Kind::*;
    let (rd, a, b) = (bit(op.rd()), bit(op.rs1()), bit(op.rs2()));
    let u = Uses { addr: 0, full: 0, base: 0, one: 0, def: rd, int: true };
    match op.kind {
        Nop | J | System | Illegal => Uses { def: 0, ..u },
        Li | AuipcX => u,
        AuipcY | Jal => Uses { int: false, ..u },
        Jalr => Uses { full: a, int: false, ..u },
        Beq | Bne | Blt | Bge | Bltu | Bgeu => Uses { addr: a | b, def: 0, ..u },
        Lb | Lh | Lw | Lbu | Lhu => Uses { full: a, base: a, one: a | rd, ..u },
        Ly => Uses { full: a, base: a, one: a | rd, int: false, ..u },
        Sb | Sh | Sw => Uses { full: a, addr: b, base: a, one: a | b, def: 0, ..u },
        Sy => Uses { full: a | b, base: a, one: a | b, def: 0, ..u },
        Addi | Slli | Slti | Sltiu | Xori | Srli | Srai | Ori | Andi => Uses { addr: a, ..u },
        Add | Sub | Sll | Slt | Sltu | Xor | Srl | Sra | Or | And | MulDiv => Uses { addr: a | b, ..u },
        YMv => Uses { full: a, int: false, ..u },
        YAddi => Uses { full: a, base: a, one: a | rd, int: false, ..u },
        YAdd => Uses { full: a, addr: b, base: a, one: a | b | rd, int: false, ..u },
        Amo | AmoY | Rvy => match quick(op) {
            Some(Quick::Bounds(_)) => Uses { full: a, base: a, one: a | rd, int: false, ..u },
            Some(Quick::Addr) => Uses { full: a, addr: b, base: a, one: a | b | rd, int: false, ..u },
            Some(Quick::Eq) => Uses { full: a | b, ..u },
            Some(Quick::Base | Quick::Len) => Uses { full: a, base: a, one: a | rd, ..u },
            None => Uses { one: a | b | rd, int: false, ..u },
        },
    }
}
