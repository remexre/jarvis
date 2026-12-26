//! Writes WebAssembly modules, as much of them as jit/ needs.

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
    Unreachable = 0,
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
    /// Branches and whether they are likely taken, by where they are in `out`.
    hints: Vec<(u32, bool)>,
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
    /// The next instruction is a `br_if` or an `if`, and most likely it does so or not.
    /// Engines that know nothing about this ignore it.
    pub fn hint(&mut self, likely: bool) {
        self.hints.push((self.out.len() as u32, likely));
    }
    /// Pops a number and goes to that one of `to`.
    pub fn br_table(&mut self, to: &[u32], other: u32) {
        self.out.push(0x0e);
        uint(&mut self.out, to.len() as u32);
        for &t in to.iter().chain([&other]) {
            uint(&mut self.out, self.depth - t);
        }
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
    /// Calls a function of a type in the table, whose index is on the stack.
    pub fn call_indirect(&mut self, ty: u32) {
        self.out.push(0x11);
        uint(&mut self.out, ty);
        self.out.push(0);
    }
}

fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    uint(out, body.len() as u32);
    out.extend(body);
}

/// Parameters and results.
pub type Type<'a> = (&'a [u8], &'a [u8]);

pub struct Func {
    /// Which one of the module's own types it has.
    pub ty: u8,
    /// How many of which type, besides the parameters.
    pub locals: Vec<(u32, u8)>,
    pub code: Code,
}

fn put_locals(out: &mut Vec<u8>, locals: &[(u32, u8)]) {
    uint(out, locals.len() as u32);
    for &(n, ty) in locals {
        uint(out, n);
        out.push(ty);
    }
}

/// A module with functions of some types, the first of which it puts in the table `e.t`, at the
/// indices in `at`. Besides that it imports a memory, `e.m`, and a function for each entry of
/// `imports`: `e.A`, `e.B` and so on. Those come first when functions are numbered, as they do
/// with types.
pub fn module(imports: &[Type], types: &[Type], at: &[u32], funcs: &[Func]) -> Vec<u8> {
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let n = imports.len() as u8;
    assert!(n <= 26);
    let mut b = vec![n + types.len() as u8];
    for (params, results) in imports.iter().chain(types) {
        b.push(0x60);
        for side in [params, results] {
            uint(&mut b, side.len() as u32);
            b.extend(*side);
        }
    }
    section(&mut out, 1, &b);
    let mut b = vec![n + 2];
    b.extend(b"\x01e\x01m\x02\0\0\x01e\x01t\x01\x70\0\0");
    for i in 0..n {
        b.extend([1, b'e', 1, b'A' + i, 0, i]);
    }
    section(&mut out, 2, &b);
    let count = funcs.len() as u32;
    let mut b = vec![];
    uint(&mut b, count);
    b.extend(funcs.iter().map(|f| n + f.ty));
    section(&mut out, 3, &b);
    let mut b = vec![];
    uint(&mut b, at.len() as u32);
    for (i, &at) in at.iter().enumerate() {
        b.extend([0, 0x41]);
        int(&mut b, at as i64);
        b.extend([0x0b, 1]);
        uint(&mut b, n as u32 + i as u32);
    }
    section(&mut out, 9, &b);
    // Hints are where they are from the start of the locals on.
    let name = b"metadata.code.branch_hint";
    let mut b = vec![name.len() as u8];
    b.extend(name);
    uint(&mut b, funcs.iter().filter(|f| !f.code.hints.is_empty()).count() as u32);
    let mut head = vec![];
    for (i, f) in funcs.iter().enumerate().filter(|(_, f)| !f.code.hints.is_empty()) {
        head.clear();
        put_locals(&mut head, &f.locals);
        uint(&mut b, n as u32 + i as u32);
        uint(&mut b, f.code.hints.len() as u32);
        for &(at, likely) in &f.code.hints {
            uint(&mut b, head.len() as u32 + at);
            b.extend([1, likely as u8]);
        }
    }
    section(&mut out, 0, &b);
    let mut b = vec![];
    uint(&mut b, count);
    for f in funcs {
        head.clear();
        put_locals(&mut head, &f.locals);
        uint(&mut b, (head.len() + f.code.out.len() + 1) as u32);
        b.extend(&head);
        b.extend(&f.code.out);
        b.push(0x0b);
    }
    section(&mut out, 10, &b);
    out
}
