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
    ("cap.rs", "c.tag && c.meta == self.meta && self.contains(c.addr)", "c.tag && c.meta == self.meta", "capabilities with the same metadata have the same bounds", "tests"),
    ("exec.rs", "const ALL: u32 = perm::R | perm::C | perm::LM;", "const ALL: u32 = perm::R | perm::C;", "the short way to load a capability ignores LM", "profile purecap"),
    ("decode.rs", "AuipcX | AuipcY | J | Jal |", "AuipcX | J | Jal |", "AUIPC takes the block's address for its own", "runs"),
    ("cpu.rs", "let at = ops[..i].iter()", "let at = ops[..0].iter()", "a trap in a block blames its first instruction", "runs"),
    ("cpu.rs", ".filter(|_| near && direct &&", ".filter(|_| near &&", "a jump to a register goes where it went before", "tests"),
    ("cpu.rs", "self.sync_to(left.wrapping_add(1));", "self.sync_to(left);", "a trap counts as retired"),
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
    ("jit/ahead.rs", "(print(&self.key, bytes) == self.pages[at as usize].print).then_some(at)", "Some(at)", "pages with the same hash count as the same", "tests"),
    ("csr.rs", "v & ENVCFG_FIOM | ENVCFG_Y", "v & (ENVCFG_FIOM | ENVCFG_Y)", "envcfg.Y writable without Zyhybrid", "purecap"),
]

JIT_MUTANTS = [
    ("jit/write.rs", "k.dirty |= u.def;", "k.dirty |= u.def & !u.addr;", "a loop's counter is not stored"),
    ("jit/write.rs", "missing = self.known.iter().fold(0, |m, k| m | k.dirty & !k.a);", "missing = 0;", "registers that one way writes are stored on the others"),
    ("jit/write.rs", "for r in each(uses(op).one & h.now.dirty) {", "for r in each(uses(op).one & h.now.dirty & !bit(op.rs2())) {", "the interpreter gets an old rs2"),
    ("jit/write.rs", "self.leave_at(off, h.n - h.k - 1, Exit::Within, h);", "self.leave_at(off, h.n - h.k, Exit::Within, h);", "a trap does not count its step"),
    ("jit/write.rs", "self.c.i32(r.steps[x]);", "self.c.i32(0);", "loops do not look at the steps left"),
    ("jit/write.rs", "k.near & !u.def", "k.near", "a register keeps the bounds of what was in it"),
    ("jit/write.rs", "            self.set_int(rd, h);\n            if self.bases & bit(rd) != 0 {", "            self.set_int(rd, h);\n            if false {", "an integer keeps the bounds of what was in its register"),
    ("jit/write.rs", "self.c.i64(size as u64);\n        self.c.op(I::I64Add);", "self.c.i64(1);\n        self.c.op(I::I64Add);", "only the first byte of an access is checked"),
    ("jit/write.rs", "h.checked[r] & need != need", "h.checked[r] & need == 0", "one permission is enough after another"),
    ("jit/mod.rs", "(true, true) => perm::R | perm::C | perm::LM,", "(true, true) => perm::R | perm::C,", "a load of a capability that has to ask the host ignores LM"),
    ("jit/write.rs", "            self.c.i32(0x1000 - range);", "            self.c.i32(0x1000);", "a group of accesses goes on past its page"),
    ("jit/write.rs", "self.c.i32(!0xfff | (size - 1));", "self.c.i32(!0xfff);", "misaligned accesses go the quick way"),
    ("jit/uses.rs", "a.0.wrapping_sub(at) & (a.1 - 1) != 0", "false", "a group may have misaligned accesses"),
    ("jit/write.rs", "                by >> 3\n", "                0\n", "a group's tags are all the first one"),
    ("jit/write.rs", "if a.size == 8 && rs2 != 0 { self.c.get(self.regs[rs2].t) } else { self.c.i32(0) }", "if rs2 != 0 && a.size == 8 { self.c.get(self.regs[rs2].t) } else { self.c.i32(1) }", "integer stores set tags"),
    ("jit/write.rs", "self.c.i32(cap::META_EF | (len >> 8) * cap::META_LE);", "self.c.i32(cap::META_EF);", "bounds of 256 bytes and more are too short"),
    ("jit/write.rs", "self.c.i64(0xffff_ffff);\n                self.c.op(I::I64LtU);", "self.c.op(I::Drop);\n                self.c.i32(1);", "what cannot be used has a length"),
    ("jit/write.rs", "self.c.ops(&[I::I64LeU, I::I32And]);", "self.c.ops(&[I::I64LeU, I::I32Or]);", "lengths past the end of the address space are cut"),
    ("jit/write.rs", "for (i, (x, y)) in [(s.a, o.a), (s.m, o.m), (s.t, o.t)]", "for (i, (x, y)) in [(s.a, o.a), (s.m, o.m), (s.m, o.m)]", "YEQ ignores tags"),
    ("jit/write.rs", "self.c.ops(&[I::I32Eqz, I::I32Or]);\n        self.c.hint(true);", "self.c.ops(&[I::I32Eqz, I::I32Or]);\n        self.c.i32(1);\n        self.c.op(I::I32Or);\n        self.c.hint(true);", "address arithmetic never loses a tag"),
    ("jit/write.rs", "        self.fetch(Mem::I32Load, self.map.pcc);\n        self.pc(off);\n        self.c.op(I::I32Ne);", "        self.pc(off);\n        self.pc(off);\n        self.c.op(I::I32Ne);", "returns go to where the call was from"),
    ("jit/write.rs", "if f3 == 4 {", "if false {", "the smallest integer by -1 traps in WebAssembly"),
    ("jit/write.rs", "self.c.op(if f3 == 1 { I::I64ExtendI32S } else { I::I64ExtendI32U });", "self.c.op(I::I64ExtendI32U);", "MULH takes the second operand as unsigned"),
    ("decode.rs", "k.0 != s as usize - 1);\n            self.forget_jumps();", "k.0 != s as usize - 1);", "compiled code outlives a change to it"),
    ("jit/mod.rs", "if self.code_ref().turn(p.slot) != p.turn {", "if false {", "compiled code outlives its page"),
    ("jit/mod.rs", "\n                || !self.translate(va, Acc::Fetch).is_ok_and(|pa| self.code_ref().find_slot(pa, mode) == Some(p.slot))", "", "code from another page outlives its mapping"),
    ("jit/mod.rs", "        if !cap::in_bounds(self.pcc_bounds, pc, 1) {", "        if false {", "leaving PCC from compiled code keeps the tag"),
    ("jit/write.rs", "const ODD: u32 = 0x1f << 20 | META_EF;", "const ODD: u32 = 0xf << 21 | META_EF;", "sealed capabilities can be used"),
    ("jit/write.rs", "    c.op(I::I64GtS);\n    unlikely(&mut c, slow);", "    c.op(I::I64GtS);\n    c.op(I::Drop);", "an address below the bounds gives other bounds"),
    ("jit/write.rs", "    c.get(m);\n    c.op(I::I32Ne);\n    unlikely(&mut c, slow);", "    c.get(m);\n    c.op(I::I32Ne);\n    c.op(I::Drop);", "any capability has the bounds of the last one there"),
    ("jit/write.rs", "self.c.i32(META_CT);\n        self.c.op(I::I32Or);\n        self.c.set(g.m);", "self.c.i32(0);\n        self.c.op(I::I32Or);\n        self.c.set(g.m);", "links are not sealed"),
    ("jit/write.rs", "        self.c.get(self.pcc.m);\n        self.c.op(I::I32Ne);\n        self.unlikely(other);", "        self.c.get(self.pcc.m);\n        self.c.op(I::I32Ne);\n        self.c.op(I::Drop);", "jumps to any capability keep PCC"),
    ("jit/write.rs", "self.fetch(Mem::I32Load, map.stamp);", "self.fetch(Mem::I32Load, valid);", "a function takes its pages to be good"),
    ("jit/mod.rs", "let (meta, base) = (self.pcc.meta, self.pcc_bounds.0);", "let (meta, base) = (0, 0);", "functions take PCC to be what it was"),
    ("jit/write.rs", "c.ops(&[I::I32And, I::I32Or, I::I64ExtendI32U]);", "c.ops(&[I::Drop, I::Drop, I::I64ExtendI32U]);", "bounds of 256 bytes and more are read as shorter"),
    ("jit/write.rs", "            self.pc(start);\n            self.c.op(I::I32Eq);", "            self.c.op(I::Drop);\n            self.c.i32(1);", "a jump through a table goes to a place that it knows"),
    ("cpu.rs", "let good = H::COMPILES && self.pcc_ok;", "let good = H::COMPILES;", "code runs with a PCC that has no tag"),
    ("jit/mod.rs", "if self.jit.stamp == stamp && self.pcc_ok {", "if self.jit.stamp == stamp {", "a call returns to a PCC that has no tag"),
    ("jit/mod.rs", "if self.jit.stamp == stamp && self.pcc_ok {", "if self.pcc_ok {", "a call returns to pages that have changed"),
    ("jit/write.rs", "            self.c.i64(!0);\n            self.c.get(g.t);\n            self.c.op(I::Select);", "            self.c.get(g.l);\n            self.c.get(g.t);\n            self.c.op(I::Select);", "a capability without its tag keeps its bounds"),
    ("jit/write.rs", "(offset_of!(Jump, meta), meta), (offset_of!(Jump, key), map.key)", "(offset_of!(Jump, meta), meta)", "jumps of compiled code outlive the page table"),
    ("cpu.rs", "let (int_mode, cheri_on) = code.mode(slot);", "let (int_mode, cheri_on) = (self.int_mode, self.cheri_on);", "code is decoded in the mode that the hart happens to be in"),
    ("jit/mod.rs", "if self.code_ref().on(p.slot) != Some(which) {", "if self.code_ref().on(p.slot).is_none() {", "a function compiled ahead takes any page that is known for its own"),
    ("jit/mod.rs", "            self.code().see(va);\n        }\n        // Getting", "        }\n        // Getting", "nobody knows what a function compiled ahead rests on"),
    ("jit/mod.rs", "            self.code().see(va);\n            if !cap", "            if !cap", "nobody knows what a function rests on"),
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
    MUTANTS = [m for m in MUTANTS if any(what in m[3] for what in opts[i + 1].split(","))]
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
