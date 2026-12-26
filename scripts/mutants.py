#!/usr/bin/env python3
"""Checks that the lockstep tests notice bugs: plants one at a time in a copy
of the core, and expects `jarvis-cosim ... reset` or `random` to report a mismatch.
A mutant with a fifth field only applies to those models. With "runs" there, it only shows
in runs of more than one step, and `jarvis-cosim ... bursts` has to report it. With
"tests", it takes a program that no random one is like, and `cargo test` has one.

    scripts/mutants.py ORACLE.so [--part I/N] [cosim options]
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
    ("cap.rs", "let r = b.wrapping_sub(0x100);\n            let a", "let r = b.wrapping_sub(0x101);\n            let a", "the short way to the bounds is off by one", "tests"),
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

args = sys.argv[1:]
part, parts = 0, 1
if "--part" in args:
    i = args.index("--part")
    part, parts = map(int, args[i + 1].split("/"))
    del args[i : i + 2]
lib, opts = str(pathlib.Path(args[0]).resolve()), args[1:]

model = pathlib.Path(args[0]).stem
MUTANTS = [m for m in MUTANTS if len(m) == 4 or model in m[4].split() or m[4] in ("runs", "tests")]
work = ROOT / "target" / f"mutants-{model}-{part}"
work.mkdir(parents=True, exist_ok=True)
survivors = 0
for file, old, new, what, *when in (m for i, m in enumerate(MUTANTS) if i % parts == part):
    for c in ("core", "cosim"):
        shutil.copytree(ROOT / "crates" / c, work / "crates" / c, dirs_exist_ok=True)
    (work / "Cargo.toml").write_text(
        '[workspace]\nresolver = "2"\nmembers = ["crates/core", "crates/cosim"]\n'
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
