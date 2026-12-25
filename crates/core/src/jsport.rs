//! The JavaScript port: how processes whose code runs outside the machine, in
//! web workers, trade messages with it. docs/js-processes.md has the protocol.
//!
//! A channel is a window of guest RAM that the guest's driver lends to the host.
//! The guest says that a window has something for the host by ringing. The host
//! answers by writing to the window and raising an interrupt. This device knows
//! nothing of what the messages mean.

use crate::bus::Ram;
use std::collections::VecDeque;

pub const CHANNELS: usize = 64;
/// Bytes in a channel's window.
pub const WINDOW: u32 = 64 << 10;

/// Something the guest did that the host has to act on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// The guest is done with the channel. Its window is no longer the host's.
    Close,
    /// The guest lent a window.
    Open,
    /// The guest rang, with a nonzero code of its choice.
    Ring(u8),
}

pub struct JsPort {
    /// Physical address of each open channel's window; 0 is closed.
    base: [u32; CHANNELS],
    /// Channels the host has raised and the guest has not acknowledged.
    raised: u64,
    events: VecDeque<(usize, Event)>,
}

impl Default for JsPort {
    fn default() -> Self {
        JsPort { base: [0; CHANNELS], raised: 0, events: VecDeque::new() }
    }
}

const ID: u32 = u32::from_le_bytes(*b"JSP1");
const RAISED: u32 = 0x10;
const CHANNEL: u32 = 0x100;

impl JsPort {
    pub const SIZE: u32 = 0x1000;

    /// Level of the interrupt line.
    pub fn irq(&self) -> bool {
        self.raised != 0
    }
    /// The host has events to take.
    pub fn busy(&self) -> bool {
        !self.events.is_empty()
    }
    pub fn next_event(&mut self) -> Option<(usize, Event)> {
        self.events.pop_front()
    }

    /// Where an open channel's window is in RAM.
    pub fn window(&self, ch: usize) -> Option<u32> {
        self.base.get(ch).copied().filter(|&b| b != 0)
    }
    /// Interrupt the guest on behalf of an open channel. After this the host
    /// must call [`crate::Cpu::update_irqs`].
    pub fn raise(&mut self, ch: usize) {
        if self.window(ch).is_some() {
            self.raised |= 1 << ch;
        }
    }

    /// Registers are words. 0 is an id, 4 the number of channels, 8 the size of
    /// a window. 0x10 and 0x14 are the raised channels; writing ones clears
    /// them. Channel n has two at 0x100 + 8n: the physical address of its window,
    /// and the doorbell.
    pub fn load(&self, off: u32) -> Option<u32> {
        Some(match off {
            0 => ID,
            4 => CHANNELS as u32,
            8 => WINDOW,
            RAISED => self.raised as u32,
            0x14 => (self.raised >> 32) as u32,
            _ => match channel(off)? {
                (ch, false) => self.base[ch],
                _ => 0,
            },
        })
    }

    /// A window that is not whole pages of RAM is refused: the address then
    /// reads back as 0.
    pub fn store(&mut self, off: u32, v: u32, ram: &Ram) -> Option<()> {
        match off {
            RAISED => self.raised &= !(v as u64),
            0x14 => self.raised &= !((v as u64) << 32),
            _ => match channel(off)? {
                (ch, false) => {
                    if self.base[ch] != 0 {
                        self.base[ch] = 0;
                        self.raised &= !(1 << ch);
                        self.events.push_back((ch, Event::Close));
                    }
                    if v != 0 && v % 4096 == 0 && ram.offset(v, WINDOW).is_some() {
                        self.base[ch] = v;
                        self.events.push_back((ch, Event::Open));
                    }
                }
                (ch, true) if self.base[ch] != 0 && v as u8 != 0 => {
                    self.events.push_back((ch, Event::Ring(v as u8)));
                }
                _ => {}
            },
        }
        Some(())
    }
}

/// The channel that a register belongs to, and whether it is the doorbell.
fn channel(off: u32) -> Option<(usize, bool)> {
    let i = off.checked_sub(CHANNEL)? as usize / 4;
    (off % 4 == 0 && i < 2 * CHANNELS).then_some((i / 2, i % 2 == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_from_open_to_close() {
        let ram = Ram::new(0x8000_0000, 1 << 20);
        let mut p = JsPort::default();
        let (base, bell) = (CHANNEL + 8 * 40, CHANNEL + 8 * 40 + 4);
        p.store(bell, 1, &ram);
        p.raise(40);
        assert!(!p.busy() && !p.irq(), "a closed channel does nothing");
        for bad in [0x8000_0800, 0x7fff_f000, 0x800f_1000, 0xffff_f000] {
            p.store(base, bad, &ram);
            assert_eq!((p.load(base), p.busy()), (Some(0), false), "{bad:x}");
        }
        p.store(base, 0x800f_0000, &ram);
        p.store(bell, 7, &ram);
        assert_eq!(p.next_event(), Some((40, Event::Open)));
        assert_eq!(p.next_event(), Some((40, Event::Ring(7))));
        p.raise(40);
        assert_eq!((p.load(0x10), p.load(0x14), p.irq()), (Some(0), Some(1 << 8), true));
        p.store(0x14, 1 << 8, &ram);
        assert!(!p.irq());
        p.raise(40);
        p.store(base, 0, &ram);
        assert_eq!((p.next_event(), p.irq()), (Some((40, Event::Close)), false));
        assert_eq!((p.window(40), p.window(99)), (None, None));
    }

    #[test]
    fn registers_end_where_they_should() {
        let p = JsPort::default();
        assert_eq!(p.load(CHANNEL + 8 * CHANNELS as u32 - 4), Some(0));
        assert_eq!(p.load(CHANNEL + 8 * CHANNELS as u32), None);
        assert_eq!(p.load(0x20), None);
    }
}
