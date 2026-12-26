#!/usr/bin/env python3
"""Checks that the lockstep tests notice bugs: plants one at a time in a copy
of the core, and expects `jarvis-cosim ... reset` or `random` to report a mismatch.
A mutant with a fifth field only applies to those models. With "runs" there, it only shows
in runs of more than one step, and `jarvis-cosim ... bursts` has to report it. With
"tests", it takes a program that no random one is like, and `cargo test` has one.

    scripts/mutants.py ORACLE.so [--part I/N, from 0/N] [--only WORDS] [cosim options]

With "jit" in place of the oracle, it plants bugs in what compiles code, and expects
scripts/check-jit.mjs to notice.
"""
import pathlib, shutil, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MUTANTS = [
    ("cap.rs", "let cb = (b < r) as i64 - a_hi;", "let cb = -a_hi;", "base correction dropped"),
    ("cap.rs", "        if d > 1 {\n            top ^= 1 << 32;", "        if d > 2 {\n            top ^= 1 << 32;", "top's wraparound correction off"),
    ("cap.rs", "e <= 0 || (e == MAX_E", "e < 0 || (e == MAX_E", "E=0 with an internal exponent accepted"),
    ("cap.rs", "if e > MAX_E - 3 {", "if e > MAX_E - 4 {", "one exponent too many always representable"),
    ("cap.rs", "if !has(p, W | C | X) { p &= !ASR }", "if !has(p, C | X) { p &= !ASR }", "ASR kept without W"),
    ("cap.rs", "p &= !(W | LM);", "p &= !LM;", "loads without LM keep W"),
    ("cap.rs", "ok = in_bounds && (exact || !need_exact)", "ok = in_bounds", "inexact bounds keep the tag"),
    ("exec.rs", "imm == 0 && src.addr & 1 == 0", "src.addr & 1 == 0", "offset jumps unseal"),
    ("exec.rs", "c.tag &= p & perm::C != 0;", "", "stores without C keep the tag"),
    ("exec.rs", "return trap(if load { cause::LOAD_ACCESS } else { cause::STORE_ACCESS }, va);", "return trap(if load { cause::LOAD_ALIGN } else { cause::STORE_ACCESS }, va);", "wrong cause for a misaligned LY"),
    ("exec.rs", "self.bus.ram_mut().store(at, size, v);\n        self.bus.wrote(at);", "self.bus.ram_mut().store(at, size, v);\n        self.reservation = None;\n        self.bus.wrote(at);", "stores cancel the reservation"),
    ("exec.rs", "((v << up) as i32 >> up) as u32", "v", "LR.B and LR.H do not extend the sign"),
    ("bus.rs", "        self.tags[off >> 3] = 0;\n", "", "integer stores leave tags set"),
    ("mmu.rs", "_ => !user || (sum && acc != Acc::Fetch),", "_ => !user || sum,", "SUM lets S fetch from user pages"),
    ("mmu.rs", "ctx = (self.csr.mstatus & (SUM | MXR)) >> 18 << 1", "ctx = (self.csr.mstatus & MXR) >> 18 << 1", "TLB ignores SUM"),
    ("mmu.rs", "if level == 1 && ppn & 0x3ff != 0 {", "if level == 2 {", "misaligned superpages accepted"),
    ("mmu.rs", "(va & (!0xfff | (size - 1))) as u64 | key", "(va & !0xfff) as u64 | key", "misaligned accesses go the short way"),
    ("mmu.rs", "if !(writes && ram.watched(off)) {", "if true {", "the TLB lets stores to code through unnoticed", "tests"),
    ("cpu.rs", "            self.tlb.protect(at);\n", "", "the TLB keeps stores to pages that become code", "tests"),
    ("cpu.rs", "        self.tlb.flush();\n        self.code().forget_jumps();", "        self.tlb.flush();", "jumps outlive the page table", "tests"),
    ("cap.rs", "let r = b.wrapping_sub(0x100);\n            let a = c.addr", "let r = b.wrapping_sub(0x101);\n            let a = c.addr", "the short way to the bounds is off by one", "tests"),
    ("cap.rs", "let r = b.wrapping_sub(0x100);\n            let a = addr", "let r = b.wrapping_sub(0x101);\n            let a = addr", "the way for compiled code to the bounds is off by one", "tests"),
    ("exec.rs", "const ALL: u32 = perm::R | perm::C | perm::LM;", "const ALL: u32 = perm::R | perm::C;", "the short way to load a capability ignores LM", "profile purecap"),
    ("decode.rs", "AuipcX | AuipcY | J | Jal |", "AuipcX | J | Jal |", "AUIPC takes the block's address for its own", "runs"),
    ("cpu.rs", "let at = ops[..i].iter()", "let at = ops[..0].iter()", "a trap in a block blames its first instruction", "runs"),
    ("cpu.rs", ".filter(|_| near && direct &&", ".filter(|_| near &&", "a jump to a register goes where it went before", "tests"),
    ("cpu.rs", "self.count(ran - 1);", "self.count(ran);", "a trap counts as retired"),
    ("csr.rs", "ok &= self.fmt.set_addr(c, base.wrapping_add(4 * MAX_IRQ)).0;", "", "vector range unchecked"),
    ("csr.rs", "0x141 | 0x341 => self.fmt.yaddrw(v, v.addr & !1, true),", "0x141 | 0x341 => self.fmt.yaddrw(v, v.addr & !1, false),", "sealed xepc loses its tag"),
    ("csr.rs", "let needs_asr = if matches!(csr, 0x07f | 0x17f | 0x37f) { write } else { need != 0 };", "let needs_asr = need != 0;", "utidc writable without ASR"),
    ("csr.rs", "s & !(SIE | SPP | MPRV) | SPIE | sie", "s & !(SIE | SPP) | SPIE | sie", "SRET leaves MPRV set"),
    ("cpu.rs", "self.next_pcc = Some(epc.unsealed());", "self.next_pcc = Some(epc);", "xRET does not unseal"),
    ("cpu.rs", "[11, 3, 7, 9, 1, 5]", "[11, 7, 3, 9, 1, 5]", "timer beats software interrupt"),
    ("rvc.rs", "(false, _) => NOP,", "(false, true) => 0,\n        (false, false) => plain,", "zero-effect hints as the model has them", "profile purecap"),
    ("rvc.rs", "(false, _) => NOP,", "(false, true) => plain,\n        (false, false) => NOP,", "zero-effect hints strip metadata in capability mode", "profile purecap"),
    ("rvc.rs", "(false, _) => NOP,", "(false, true) => NOP,\n        (false, false) => plain,", "zero-effect hints strip metadata in integer mode", "profile"),
    ("exec.rs", "if ok || !self.cfg.sail_compat {", "if ok {", "SC.Y without a reservation skips the address check", "profile purecap"),
    ("csr.rs", "        if self.cfg.sail_compat {\n            m |= FS | VS;", "        if true {\n            m |= FS | VS;", "FS and VS writable", "profile purecap"),
    ("cap.rs", "        if ext.hybrid {\n            for i", "        if true {\n            for i", "integer-mode encodings valid without Zyhybrid", "purecap"),
    ("cap.rs", "let ap = if self.ext.hybrid { 0o11 } else { 0o10 };", "let ap = 0o11;", "infinite capability in integer mode without Zyhybrid", "purecap"),
    ("exec.rs", "6 if hybrid =>", "6 =>", "YMODER exists without Zyhybrid", "purecap"),
    ("exec.rs", "0b0101011 if hybrid && rd != 0 =>", "0b0101011 if rd != 0 =>", "YMODEW exists without Zyhybrid", "purecap"),
    ("exec.rs", "0b0101011 if hybrid && rs1 == 0", "0b0101011 if rs1 == 0", "YMODESW exists without Zyhybrid", "purecap"),
    ("csr.rs", "0x03f => self.cfg.ext.hybrid && self.cheri_on,", "0x03f => self.cheri_on,", "ddc exists without Zyhybrid", "purecap"),
    ("csr.rs", "v & ENVCFG_FIOM | ENVCFG_Y", "v & (ENVCFG_FIOM | ENVCFG_Y)", "envcfg.Y writable without Zyhybrid", "purecap"),
]

JIT_MUTANTS = [
    ("jit.rs", "k.dirty |= u.def;", "k.dirty |= u.def & !u.addr;", "a loop's counter is not stored"),
    ("jit.rs", "missing = self.known.iter().fold(0, |m, k| m | k.dirty & !k.a);", "missing = 0;", "registers that one way writes are stored on the others"),
    ("jit.rs", "for r in each(uses(op).one & h.now.dirty) {", "for r in each(uses(op).one & h.now.dirty & !bit(op.rs2())) {", "the interpreter gets an old rs2"),
    ("jit.rs", "self.steps(h.n - h.k - 1);", "self.steps(h.n - h.k);", "a trap does not count its step"),
    ("jit.rs", "self.c.i32(self.r.steps[x]);", "self.c.i32(0);", "loops do not look at the steps left"),
    ("jit.rs", "k.near & !u.def", "k.near", "a register keeps the bounds of what was in it"),
    ("jit.rs", "            self.set_int(rd, h);\n            if self.bases & bit(rd) != 0 {", "            self.set_int(rd, h);\n            if false {", "an integer keeps the bounds of what was in its register"),
    ("jit.rs", "self.c.i64(size as u64);\n        self.c.op(I::I64Add);", "self.c.i64(1);\n        self.c.op(I::I64Add);", "only the first byte of an access is checked"),
    ("jit.rs", "h.checked[r] & need == need", "h.checked[r] & need != 0", "one permission is enough after another"),
    ("jit.rs", "h.checked[rs1] |= a.need & (perm::R | perm::W);", "h.checked[rs1] |= a.need;", "a slow load of a capability vouches for LM"),
    ("jit.rs", "            self.c.i32(0x1000 - range);", "            self.c.i32(0x1000);", "a group of accesses goes on past its page"),
    ("jit.rs", "self.c.i32(!0xfff | (size - 1));", "self.c.i32(!0xfff);", "misaligned accesses go the quick way"),
    ("jit.rs", "a.0.wrapping_sub(at) & (a.1 - 1) != 0", "false", "a group may have misaligned accesses"),
    ("jit.rs", "                by >> 3\n", "                0\n", "a group's tags are all the first one"),
    ("jit.rs", "if a.size == 8 && rs2 != 0 { self.c.get(self.regs[rs2].t) } else { self.c.i32(0) }", "if rs2 != 0 && a.size == 8 { self.c.get(self.regs[rs2].t) } else { self.c.i32(1) }", "integer stores set tags"),
    ("jit.rs", "self.c.i32(cap::META_EF | (len >> 8) * cap::META_LE);", "self.c.i32(cap::META_EF);", "bounds of 256 bytes and more are too short"),
    ("jit.rs", "self.c.i64(0xffff_ffff);", "self.c.i64(0x1_0000_0000);", "the length of everything is 0"),
    ("jit.rs", "for (i, (x, y)) in [(s.a, o.a), (s.m, o.m), (s.t, o.t)]", "for (i, (x, y)) in [(s.a, o.a), (s.m, o.m), (s.m, o.m)]", "YEQ ignores tags"),
    ("jit.rs", "self.c.ops(&[I::I32Eqz, I::I32Or]);\n        self.c.start_if();", "self.c.ops(&[I::I32Eqz, I::I32Or]);\n        self.c.i32(1);\n        self.c.op(I::I32Or);\n        self.c.start_if();", "address arithmetic never loses a tag"),
    ("jit.rs", "self.pc(back);\n                    self.c.op(I::I32Ne);", "self.c.get(s.a);\n                    self.c.op(I::I32Ne);", "returns go to where the call was from"),
    ("jit.rs", "if f3 == 4 {", "if false {", "the smallest integer by -1 traps in WebAssembly"),
    ("jit.rs", "self.c.op(if f3 == 1 { I::I64ExtendI32S } else { I::I64ExtendI32U });", "self.c.op(I::I64ExtendI32U);", "MULH takes the second operand as unsigned"),
    ("decode.rs", "            self.turns[s as usize - 1] += 1;\n            self.forget_jumps();", "            self.turns[s as usize - 1] += 1;", "compiled code outlives a change to it"),
    ("jit.rs", "&& self.translate(va, Acc::Fetch).is_ok_and(|pa| code.find_slot(pa, mode) == Some(p.slot))", "", "code from another page outlives its mapping"),
    ("decode.rs", "        (b.func, b.cold) = (0, cold);\n        self.forget_jumps();", "        (b.func, b.cold) = (0, cold);", "jumps outlive the function that they went to"),
    ("decode.rs", "block, ..NO_JUMP };", "block, func: self.blocks[block as usize].func, steps: 9 };", "a jump that the interpreter made vouches for a function"),
    ("cpu.rs", "LEFT_BEFORE => before = true,", "LEFT_BEFORE => before = false,", "an instruction for the interpreter is compiled again"),
    ("cpu.rs", "(self.pcc.addr, self.next_pc) = (pc, next);", "self.next_pc = next;", "leaving PCC from compiled code keeps the tag"),
    ("cap.rs", "let odd = meta & (self.reserved_mask() | META_CT)", "let odd = meta & self.reserved_mask()", "sealed capabilities can be used"),
]

args = sys.argv[1:]
part, parts = 0, 1
if "--part" in args:
    i = args.index("--part")
    part, parts = map(int, args[i + 1].split("/"))
    if part >= parts:
        sys.exit("parts count from 0")
    del args[i : i + 2]
if args[0] == "jit":
    MUTANTS = JIT_MUTANTS
lib, opts = str(pathlib.Path(args[0]).resolve()), args[1:]

model = pathlib.Path(args[0]).stem
jit = model == "jit"
if "--only" in opts:
    i = opts.index("--only")
    MUTANTS = [m for m in MUTANTS if opts[i + 1] in m[3]]
    del opts[i : i + 2]
MUTANTS = [m for m in MUTANTS if len(m) == 4 or model in m[4].split() or m[4] in ("runs", "tests")]
work = ROOT / "target" / f"mutants-{model}-{part}"
work.mkdir(parents=True, exist_ok=True)
survivors = 0
for file, old, new, what, *when in (m for i, m in enumerate(MUTANTS) if i % parts == part):
    crates = ["core", "cosim"] + ["wasm", "jitcheck"] * jit
    for c in crates:
        shutil.copytree(ROOT / "crates" / c, work / "crates" / c, dirs_exist_ok=True)
    (work / "Cargo.toml").write_text(
        '[workspace]\nresolver = "2"\nmembers = [' + ", ".join(f'"crates/{c}"' for c in crates) + ']\n'
        '[workspace.package]\nversion = "0.0.0"\nedition = "2021"\npublish = false\n'
        "[profile.release]\ncodegen-units = 16\n"
    )
    path = work / "crates" / "core" / "src" / file
    text = path.read_text()
    if text.count(old) != 1:
        print(f"STALE     {file}: {what}: pattern found {text.count(old)} times")
        survivors += 1
        continue
    path.write_text(text.replace(old, new))
    if jit:
        target = ["--target", "wasm32-unknown-unknown"]
        subprocess.run(["cargo", "build", "--release", "-q", "-p", "jarvis-jitcheck", *target], cwd=work, check=True, stderr=subprocess.DEVNULL)
        wasm = work / "target/wasm32-unknown-unknown/release/jarvis_jitcheck.wasm"
        try:
            r = subprocess.run(["node", ROOT / "scripts/check-jit.mjs", "--wasm", wasm, *opts], capture_output=True, text=True, timeout=300)
            how = r.stdout.split(":")[0] if "seed " in r.stdout else r.returncode and "stopped"
        except subprocess.TimeoutExpired:
            how = "hangs"
        survivors += not how
        print(f"{'caught' if how else 'SURVIVED'}  {file}: {what}  {how or ''}", flush=True)
        continue
    subprocess.run(["cargo", "build", "--release", "-q"], cwd=work, check=True, stderr=subprocess.DEVNULL)
    cosim = work / "target/release/jarvis-cosim"
    if when == ["tests"]:
        r = subprocess.run(["cargo", "test", "--release", "-q", "-p", "jarvis-core"], cwd=work, capture_output=True, text=True)
        survivors += r.returncode == 0
        failed = " ".join(l.split()[1] for l in r.stdout.splitlines() if l.startswith("---- "))
        print(f"{'caught' if r.returncode else 'SURVIVED'}  {file}: {what}  {failed}", flush=True)
        continue
    r = subprocess.run([cosim, lib, "reset"], capture_output=True, text=True)
    at_reset = "differ" in r.stdout
    if not at_reset:
        r = subprocess.run([cosim, lib, "bursts" if when == ["runs"] else "random", *opts], capture_output=True, text=True)
    # A mutant may also trip one of the core's own assertions.
    caught = at_reset or "seed " in r.stdout or r.returncode == 101
    survivors += not caught
    at = "at reset" if at_reset else r.stdout.split(":")[0] if "seed " in r.stdout else "panicked" if caught else ""
    print(f"{'caught' if caught else 'SURVIVED'}  {file}: {what}  {at}", flush=True)
sys.exit(survivors > 0)
