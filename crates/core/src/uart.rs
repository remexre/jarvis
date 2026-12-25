//! A 16550A serial port, as Linux's 8250 driver sees one: byte registers, an
//! instant transmitter, and a receive queue the host can fill at any rate.

use std::collections::VecDeque;

const IER_RX: u8 = 1 << 0;
const IER_THRE: u8 = 1 << 1;
const LCR_DLAB: u8 = 1 << 7;
const MCR_LOOP: u8 = 1 << 4;
const LSR_DR: u8 = 1 << 0;
/// Transmit holding register and shifter both empty.
const LSR_IDLE: u8 = 3 << 5;

#[derive(Default)]
pub struct Uart {
    /// Bytes the guest sent.
    pub tx: Vec<u8>,
    /// Bytes waiting for the guest to read.
    pub rx: VecDeque<u8>,
    ier: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    divisor: [u8; 2],
    fifo: bool,
    /// The transmitter went idle and nobody has read IIR since.
    thre: bool,
}

impl Uart {
    pub const SIZE: u32 = 8;

    /// Level of the interrupt line.
    pub fn irq(&self) -> bool {
        self.iir() & 1 == 0
    }

    fn iir(&self) -> u8 {
        if self.ier & IER_RX != 0 && !self.rx.is_empty() {
            4
        } else if self.ier & IER_THRE != 0 && self.thre {
            2
        } else {
            1
        }
    }

    pub fn load(&mut self, reg: u32) -> u8 {
        match reg {
            0 | 1 if self.lcr & LCR_DLAB != 0 => self.divisor[reg as usize],
            0 => self.rx.pop_front().unwrap_or(0),
            1 => self.ier,
            2 => {
                let id = self.iir();
                if id == 2 {
                    self.thre = false;
                }
                id | if self.fifo { 0xc0 } else { 0 }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => LSR_IDLE | if self.rx.is_empty() { 0 } else { LSR_DR },
            // CTS, DSR, RI and DCD follow the outputs in loopback; otherwise
            // the line is always up.
            6 if self.mcr & MCR_LOOP != 0 => {
                let m = self.mcr;
                (m & 2) << 3 | (m & 1) << 5 | (m & 0xc) << 4
            }
            6 => 0xb0,
            _ => self.scr,
        }
    }

    pub fn store(&mut self, reg: u32, v: u8) {
        match reg {
            0 | 1 if self.lcr & LCR_DLAB != 0 => self.divisor[reg as usize] = v,
            0 => {
                if self.mcr & MCR_LOOP != 0 {
                    self.rx.push_back(v);
                } else {
                    self.tx.push(v);
                }
                self.thre = true;
            }
            1 => {
                // Enabling the interrupt while idle raises it at once.
                self.thre |= v & !self.ier & IER_THRE != 0;
                self.ier = v & 0xf;
            }
            // FCR. A receive reset is ignored: the queue is the host's, and
            // drivers reset the FIFO on open, which would lose typed input.
            2 => self.fifo = v & 1 != 0,
            3 => self.lcr = v,
            4 => self.mcr = v & 0x1f,
            7 => self.scr = v,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupts() {
        let mut u = Uart::default();
        assert!(!u.irq());
        u.store(1, 3);
        assert!(u.irq());
        assert_eq!(u.load(2), 2, "transmitter empty");
        assert!(!u.irq(), "reading IIR clears it");
        u.rx.extend(b"ab");
        assert_eq!(u.load(2), 4);
        assert_eq!(u.load(2), 4, "receive data stays until it is read");
        assert_eq!((u.load(5) & 1, u.load(0), u.load(0)), (1, b'a', b'b'));
        assert_eq!((u.load(5) & 1, u.irq()), (0, false));
        u.store(0, b'x');
        assert!(u.irq());
        assert_eq!(u.tx, b"x");
    }

    #[test]
    fn divisor_latch_hides_data() {
        let mut u = Uart::default();
        u.rx.push_back(9);
        u.store(3, 0x83);
        u.store(0, 0x12);
        u.store(1, 0x34);
        assert_eq!((u.load(0), u.load(1)), (0x12, 0x34));
        u.store(3, 3);
        assert_eq!((u.load(0), u.load(1)), (9, 0));
        assert!(u.tx.is_empty());
    }
}
