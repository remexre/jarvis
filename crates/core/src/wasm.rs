//! Writes WebAssembly modules, as much of them as jit.rs needs.

/// Appends an unsigned LEB128.
fn uint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
/// A signed one.
fn int(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let b = v as u8 & 0x7f;
        v >>= 7;
        if v == 0 && b & 0x40 == 0 || v == -1 && b & 0x40 != 0 {
            return out.push(b);
        }
        out.push(b | 0x80);
    }
}

pub const I32: u8 = 0x7f;
pub const I64: u8 = 0x7e;

/// Instructions without operands of their own.
#[derive(Clone, Copy)]
#[repr(u8)]
#[allow(dead_code)]
pub enum I {
    Return = 0x0f,
    Drop = 0x1a,
    Select,
    Else = 0x05,
    End = 0x0b,
    I32Eqz = 0x45,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I32Add = 0x6a,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I64Add = 0x7c,
    I64Sub,
    I64Mul = 0x7e,
    I64Or = 0x84,
    I64Shl = 0x86,
    I64ShrU = 0x88,
    I32WrapI64 = 0xa7,
    I64ExtendI32S = 0xac,
    I64ExtendI32U = 0xad,
}

/// Loads and stores, with the alignment that they have here.
#[derive(Clone, Copy)]
pub enum Mem {
    I32Load = 0x28 | 2 << 8,
    I64Load = 0x29 | 3 << 8,
    I32Load8S = 0x2c,
    I32Load8U = 0x2d,
    I32Load16S = 0x2e | 1 << 8,
    I32Load16U = 0x2f | 1 << 8,
    I32Store = 0x36 | 2 << 8,
    I64Store = 0x37 | 3 << 8,
    I32Store8 = 0x3a,
    I32Store16 = 0x3b | 1 << 8,
}

/// The body of a function. Blocks give no values.
#[derive(Default)]
pub struct Code {
    pub out: Vec<u8>,
    /// How many blocks are open.
    pub depth: u32,
}

impl Code {
    pub fn op(&mut self, i: I) {
        self.out.push(i as u8);
        if let I::End = i {
            self.depth -= 1;
        }
    }
    pub fn ops(&mut self, list: &[I]) {
        for &i in list {
            self.op(i);
        }
    }
    /// Opens a block, and returns what `br` and `br_if` take to leave it.
    pub fn block(&mut self) -> u32 {
        self.open(0x02)
    }
    /// The same for a loop, and to start it again.
    pub fn start_loop(&mut self) -> u32 {
        self.open(0x03)
    }
    pub fn start_if(&mut self) -> u32 {
        self.open(0x04)
    }
    fn open(&mut self, op: u8) -> u32 {
        self.out.extend([op, 0x40]);
        self.depth += 1;
        self.depth
    }
    pub fn br(&mut self, to: u32) {
        self.out.push(0x0c);
        uint(&mut self.out, self.depth - to);
    }
    pub fn br_if(&mut self, to: u32) {
        self.out.push(0x0d);
        uint(&mut self.out, self.depth - to);
    }
    pub fn get(&mut self, local: u32) {
        self.out.push(0x20);
        uint(&mut self.out, local);
    }
    pub fn set(&mut self, local: u32) {
        self.out.push(0x21);
        uint(&mut self.out, local);
    }
    pub fn tee(&mut self, local: u32) {
        self.out.push(0x22);
        uint(&mut self.out, local);
    }
    pub fn i32(&mut self, v: u32) {
        self.out.push(0x41);
        int(&mut self.out, v as i32 as i64);
    }
    pub fn i64(&mut self, v: u64) {
        self.out.push(0x42);
        int(&mut self.out, v as i64);
    }
    pub fn mem(&mut self, m: Mem, offset: u32) {
        self.out.extend((m as u16).to_le_bytes());
        uint(&mut self.out, offset);
    }
    /// Calls a function by its number: the imports come first.
    pub fn call(&mut self, func: u32) {
        self.out.push(0x10);
        uint(&mut self.out, func);
    }
}

fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    uint(out, body.len() as u32);
    out.extend(body);
}

/// Parameters and results.
pub type Type<'a> = (&'a [u8], &'a [u8]);

/// A module with one function, the export `f`. It imports a memory, `e.m`, and a function
/// for each entry of `imports`, `e.0` and so on. `locals` is how many of which type, besides
/// the parameters.
pub fn module(imports: &[Type], ty: Type, locals: &[(u32, u8)], code: &[u8]) -> Vec<u8> {
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let n = imports.len() as u8;
    assert!(n < 10);
    let mut b = vec![n + 1];
    for (params, results) in imports.iter().chain([&ty]) {
        b.push(0x60);
        for side in [params, results] {
            uint(&mut b, side.len() as u32);
            b.extend(*side);
        }
    }
    section(&mut out, 1, &b);
    let mut b = vec![n + 1];
    b.extend(b"\x01e\x01m\x02\0\0");
    for i in 0..n {
        b.extend([1, b'e', 1, b'0' + i, 0, i]);
    }
    section(&mut out, 2, &b);
    section(&mut out, 3, &[1, n]);
    section(&mut out, 7, &[1, 1, b'f', 0, n]);
    let mut body = vec![];
    uint(&mut body, locals.len() as u32);
    for &(n, ty) in locals {
        uint(&mut body, n);
        body.push(ty);
    }
    body.extend(code);
    body.push(0x0b);
    let mut b = vec![1];
    uint(&mut b, body.len() as u32);
    b.extend(body);
    section(&mut out, 10, &b);
    out
}
