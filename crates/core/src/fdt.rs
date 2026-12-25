//! The device tree that describes [`crate::Board`] to firmware and Linux.

use crate::bus::{CLINT_BASE, PLIC_BASE, POWEROFF_BASE, RAM_BASE, UART_BASE, UART_IRQ};
use crate::bus::{Clint, CONSOLE_BASE, CONSOLE_IRQ, DISK_BASE, DISK_IRQ, JS_BASE, JS_IRQ, P9_BASE, P9_IRQ, TIMEBASE_HZ};
use crate::disk::Disk;
use crate::jsport::JsPort;
use crate::p9::P9;
use crate::plic::{self, Plic};
use crate::virtio::Virtio;

/// Writes the flattened format, version 17.
#[derive(Default)]
struct Writer {
    body: Vec<u8>,
    strings: Vec<u8>,
}

impl Writer {
    fn word(&mut self, v: u32) {
        self.body.extend(v.to_be_bytes());
    }
    fn pad(&mut self) {
        self.body.resize(self.body.len().next_multiple_of(4), 0);
    }
    fn node(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
        self.word(1);
        self.body.extend(name.bytes().chain([0]));
        self.pad();
        f(self);
        self.word(2);
    }
    fn bytes(&mut self, name: &str, v: &[u8]) {
        let name: Vec<u8> = name.bytes().chain([0]).collect();
        let at = self.strings.windows(name.len()).position(|w| w == name).unwrap_or_else(|| {
            self.strings.extend(&name);
            self.strings.len() - name.len()
        });
        self.word(3);
        self.word(v.len() as u32);
        self.word(at as u32);
        self.body.extend(v);
        self.pad();
    }
    fn cells(&mut self, name: &str, v: &[u32]) {
        self.bytes(name, &v.iter().flat_map(|c| c.to_be_bytes()).collect::<Vec<_>>());
    }
    /// One string, or several separated by NULs.
    fn str(&mut self, name: &str, v: &str) {
        self.bytes(name, &[v.as_bytes(), &[0]].concat());
    }
    fn flag(&mut self, name: &str) {
        self.bytes(name, &[]);
    }

    fn finish(mut self) -> Vec<u8> {
        self.word(9);
        // An empty reservation map sits between the header and the body.
        let (header, map) = (40, 16);
        let body = self.body.len() as u32;
        let strings = self.strings.len() as u32;
        let at = header + map + body;
        let head =
            [0xd00d_feed, at + strings, header + map, at, header, 17, 16, 0, strings, body];
        let mut out: Vec<u8> = head.iter().flat_map(|w: &u32| w.to_be_bytes()).collect();
        out.extend([0; 16]);
        out.extend(self.body);
        out.extend(self.strings);
        out
    }
}

/// The tree for a board with `ram` bytes of RAM. `seed` is for the guest's random
/// numbers. `initrd` is a physical address range; `js` and `console` are whether there
/// is a JavaScript port and a virtio console, `disks` how many disks and `mounts` how
/// many file systems there are.
#[allow(clippy::too_many_arguments)]
pub fn board(
    ram: u32,
    bootargs: &str,
    seed: &[u8],
    initrd: Option<(u32, u32)>,
    js: bool,
    console: bool,
    disks: usize,
    mounts: usize,
) -> Vec<u8> {
    const CPU_INTC: u32 = 1;
    const PLIC: u32 = 2;
    const SYSCON: u32 = 3;
    let mut w = Writer::default();
    w.node("", |w| {
        w.cells("#address-cells", &[1]);
        w.cells("#size-cells", &[1]);
        w.str("compatible", "remexre,jarvis");
        w.str("model", "jarvis v1");
        w.node("chosen", |w| {
            w.str("bootargs", bootargs);
            w.bytes("rng-seed", seed);
            w.str("stdout-path", &format!("/soc/serial@{UART_BASE:x}"));
            if let Some((start, end)) = initrd {
                w.cells("linux,initrd-start", &[start]);
                w.cells("linux,initrd-end", &[end]);
            }
        });
        w.node(&format!("memory@{RAM_BASE:x}"), |w| {
            w.str("device_type", "memory");
            w.cells("reg", &[RAM_BASE, ram]);
        });
        w.node("cpus", |w| {
            w.cells("#address-cells", &[1]);
            w.cells("#size-cells", &[0]);
            w.cells("timebase-frequency", &[TIMEBASE_HZ]);
            w.node("cpu@0", |w| {
                w.str("device_type", "cpu");
                w.cells("reg", &[0]);
                w.str("status", "okay");
                w.str("compatible", "riscv");
                w.str("mmu-type", "riscv,sv32");
                w.str("riscv,isa-base", "rv32i");
                let ext = "i\0m\0a\0c\0zicntr\0zicsr\0zifencei\0sstc\0svade\0y\0zyhybrid";
                w.str("riscv,isa-extensions", ext);
                w.str("riscv,isa", "rv32imac_zicntr_zicsr_zifencei_sstc_svade_y_zyhybrid");
                w.node("interrupt-controller", |w| {
                    w.cells("#interrupt-cells", &[1]);
                    w.flag("interrupt-controller");
                    w.str("compatible", "riscv,cpu-intc");
                    w.cells("phandle", &[CPU_INTC]);
                });
            });
        });
        w.node("soc", |w| {
            w.cells("#address-cells", &[1]);
            w.cells("#size-cells", &[1]);
            w.str("compatible", "simple-bus");
            w.flag("ranges");
            w.node(&format!("clint@{CLINT_BASE:x}"), |w| {
                w.str("compatible", "sifive,clint0\0riscv,clint0");
                w.cells("reg", &[CLINT_BASE, Clint::SIZE]);
                // Machine software and timer interrupts.
                w.cells("interrupts-extended", &[CPU_INTC, 3, CPU_INTC, 7]);
            });
            w.node(&format!("interrupt-controller@{PLIC_BASE:x}"), |w| {
                w.str("compatible", "sifive,plic-1.0.0\0riscv,plic0");
                w.cells("reg", &[PLIC_BASE, Plic::SIZE]);
                w.cells("#address-cells", &[0]);
                w.cells("#interrupt-cells", &[1]);
                w.flag("interrupt-controller");
                // Machine and supervisor external interrupts, in context order.
                w.cells("interrupts-extended", &[CPU_INTC, 11, CPU_INTC, 9]);
                w.cells("riscv,ndev", &[plic::SOURCES as u32 - 1]);
                w.cells("phandle", &[PLIC]);
            });
            w.node(&format!("serial@{UART_BASE:x}"), |w| {
                w.str("compatible", "ns16550a");
                w.cells("reg", &[UART_BASE, 0x100]);
                w.cells("clock-frequency", &[3_686_400]);
                w.cells("interrupt-parent", &[PLIC]);
                w.cells("interrupts", &[UART_IRQ]);
            });
            if js {
                w.node(&format!("js@{JS_BASE:x}"), |w| {
                    w.str("compatible", "remexre,jarvis-js");
                    w.cells("reg", &[JS_BASE, JsPort::SIZE]);
                    w.cells("interrupt-parent", &[PLIC]);
                    w.cells("interrupts", &[JS_IRQ]);
                });
            }
            let console = console.then_some((CONSOLE_BASE, CONSOLE_IRQ));
            let disks = (0..disks as u32).map(|n| (DISK_BASE + n * Disk::SIZE, DISK_IRQ + n));
            let mounts = (0..mounts as u32).map(|n| (P9_BASE + n * P9::SIZE, P9_IRQ + n));
            for (at, irq) in console.into_iter().chain(disks).chain(mounts) {
                w.node(&format!("virtio@{at:x}"), |w| {
                    w.str("compatible", "virtio,mmio");
                    w.cells("reg", &[at, Virtio::SIZE]);
                    w.cells("interrupt-parent", &[PLIC]);
                    w.cells("interrupts", &[irq]);
                });
            }
            w.node(&format!("syscon@{POWEROFF_BASE:x}"), |w| {
                w.str("compatible", "syscon");
                // OpenSBI wants regions of at least 8 bytes.
                w.cells("reg", &[POWEROFF_BASE, 0x1000]);
                w.cells("phandle", &[SYSCON]);
            });
        });
        // The value written is the exit code that the host sees.
        for (node, value) in [("poweroff", 0), ("reboot", 1)] {
            w.node(node, |w| {
                w.str("compatible", &format!("syscon-{node}"));
                w.cells("regmap", &[SYSCON]);
                w.cells("offset", &[0]);
                w.cells("value", &[value]);
            });
        }
    });
    w.finish()
}
