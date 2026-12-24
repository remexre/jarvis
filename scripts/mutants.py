#!/usr/bin/env python3
"""Checks that the lockstep tests notice bugs: plants one at a time in a copy
of the core, and expects `jarvis-cosim ... random` to report a mismatch.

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
    ("exec.rs", "self.poll_timer |= device;\n                Ok(())", "self.poll_timer |= device;\n                self.reservation = None;\n                Ok(())", "stores cancel the reservation"),
    ("bus.rs", "        self.tags[off >> 6] &= !(1 << ((off >> 3) & 7));\n    }\n\n    #[inline(always)]\n    pub fn tag", "    }\n\n    #[inline(always)]\n    pub fn tag", "integer stores leave tags set"),
    ("mmu.rs", "_ => !user || (sum && acc != Acc::Fetch),", "_ => !user || sum,", "SUM lets S fetch from user pages"),
    ("mmu.rs", "ctx = (self.csr.mstatus & (SUM | MXR)) >> 18 << 1", "ctx = (self.csr.mstatus & MXR) >> 18 << 1", "TLB ignores SUM"),
    ("mmu.rs", "if level == 1 && ppn & 0x3ff != 0 {", "if level == 2 {", "misaligned superpages accepted"),
    ("csr.rs", "ok &= self.fmt.set_addr(c, base.wrapping_add(4 * MAX_IRQ)).0;", "", "vector range unchecked"),
    ("csr.rs", "0x141 | 0x341 => self.fmt.yaddrw(v, v.addr & !1, true),", "0x141 | 0x341 => self.fmt.yaddrw(v, v.addr & !1, false),", "sealed xepc loses its tag"),
    ("csr.rs", "let needs_asr = if matches!(csr, 0x07f | 0x17f | 0x37f) { write } else { need != 0 };", "let needs_asr = need != 0;", "utidc writable without ASR"),
    ("csr.rs", "s & !(SIE | SPP | MPRV) | SPIE | sie", "s & !(SIE | SPP) | SPIE | sie", "SRET leaves MPRV set"),
    ("cpu.rs", "self.next_pcc = Some(epc.unsealed());", "self.next_pcc = Some(epc);", "xRET does not unseal"),
    ("cpu.rs", "[11, 3, 7, 9, 1, 5]", "[11, 7, 3, 9, 1, 5]", "timer beats software interrupt"),
]

args = sys.argv[1:]
part, parts = 0, 1
if "--part" in args:
    i = args.index("--part")
    part, parts = map(int, args[i + 1].split("/"))
    del args[i : i + 2]
lib, opts = str(pathlib.Path(args[0]).resolve()), args[1:]

work = ROOT / "target" / f"mutants-{part}"
work.mkdir(parents=True, exist_ok=True)
survivors = 0
for n, (file, old, new, what) in enumerate(m for i, m in enumerate(MUTANTS) if i % parts == part):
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
    r = subprocess.run(
        [work / "target/release/jarvis-cosim", lib, "random", *opts], capture_output=True, text=True
    )
    # A mutant may also trip one of the core's own assertions.
    caught = "seed " in r.stdout or r.returncode == 101
    survivors += not caught
    at = r.stdout.split(":")[0] if "seed " in r.stdout else "panicked" if caught else ""
    print(f"{'caught' if caught else 'SURVIVED'}  {file}: {what}  {at}", flush=True)
sys.exit(survivors > 0)
