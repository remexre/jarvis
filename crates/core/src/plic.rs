//! A platform-level interrupt controller for one hart: 31 level-triggered
//! sources, and two contexts (M-mode, then S-mode).

/// Sources, counting the reserved source 0.
pub const SOURCES: usize = 32;
const MAX_PRIORITY: u32 = 7;

#[derive(Default)]
struct Context {
    enable: u32,
    threshold: u32,
}

#[derive(Default)]
pub struct Plic {
    /// Input levels, one bit per source. The board keeps these up to date.
    pub lines: u32,
    priority: [u32; SOURCES],
    /// Claimed and not yet completed; such a source cannot pend again.
    claimed: u32,
    ctx: [Context; 2],
}

impl Plic {
    pub const SIZE: u32 = 0x40_0000;

    fn pending(&self) -> u32 {
        self.lines & !self.claimed & !1
    }

    /// The highest-priority enabled pending source; ties go to the lowest id.
    fn best(&self, ctx: usize) -> u32 {
        let c = &self.ctx[ctx];
        let (mut id, mut prio) = (0, 0);
        let mut set = self.pending() & c.enable;
        while set != 0 {
            let i = set.trailing_zeros();
            set &= set - 1;
            if self.priority[i as usize] > prio {
                (id, prio) = (i, self.priority[i as usize]);
            }
        }
        id
    }

    /// Whether the hart's external interrupt for `ctx` (0 is M, 1 is S) is up.
    pub fn irq(&self, ctx: usize) -> bool {
        self.priority[self.best(ctx) as usize] > self.ctx[ctx].threshold
    }

    pub fn load(&mut self, off: u32) -> u32 {
        match (off, decode(off)) {
            (0..=0x7c, _) => self.priority[off as usize / 4],
            (0x1000, _) => self.pending(),
            (_, Some((c, Reg::Enable))) => self.ctx[c].enable,
            (_, Some((c, Reg::Threshold))) => self.ctx[c].threshold,
            (_, Some((c, Reg::Claim))) => {
                // The threshold gates the interrupt, not the claim.
                let id = self.best(c);
                self.claimed |= 1 << id & !1;
                id
            }
            _ => 0,
        }
    }

    pub fn store(&mut self, off: u32, v: u32) {
        match (off, decode(off)) {
            (4..=0x7c, _) => self.priority[off as usize / 4] = v & MAX_PRIORITY,
            (_, Some((c, Reg::Enable))) => self.ctx[c].enable = v & !1,
            (_, Some((c, Reg::Threshold))) => self.ctx[c].threshold = v & MAX_PRIORITY,
            // A completion for a source this context has disabled is ignored.
            (_, Some((c, Reg::Claim))) if v < 32 => {
                self.claimed &= !(1 << v & self.ctx[c].enable);
            }
            _ => {}
        }
    }
}

enum Reg {
    Enable,
    Threshold,
    Claim,
}
fn decode(off: u32) -> Option<(usize, Reg)> {
    Some(match off {
        0x2000 | 0x2080 => ((off >> 7 & 1) as usize, Reg::Enable),
        0x20_0000 | 0x20_1000 => ((off >> 12 & 1) as usize, Reg::Threshold),
        0x20_0004 | 0x20_1004 => ((off >> 12 & 1) as usize, Reg::Claim),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const S_ENABLE: u32 = 0x2080;
    const S_THRESHOLD: u32 = 0x20_1000;
    const S_CLAIM: u32 = 0x20_1004;

    #[test]
    fn claim_and_complete() {
        let mut p = Plic::default();
        p.lines = 1 << 10 | 1 << 11;
        assert!(!p.irq(1));
        p.store(4 * 10, 1);
        p.store(4 * 11, 2);
        assert!(!p.irq(1), "not enabled yet");
        p.store(S_ENABLE, 1 << 10 | 1 << 11);
        assert!(p.irq(1) && !p.irq(0));
        assert_eq!(p.load(0x1000), 1 << 10 | 1 << 11);
        assert_eq!(p.load(S_CLAIM), 11, "higher priority first");
        assert_eq!(p.load(S_CLAIM), 10);
        assert_eq!(p.load(S_CLAIM), 0);
        assert!(!p.irq(1));
        p.store(S_CLAIM, 11);
        assert!(p.irq(1), "the line is still up, so it pends again");
        p.lines = 0;
        assert!(!p.irq(1));
    }

    #[test]
    fn threshold() {
        let mut p = Plic::default();
        p.lines = 1 << 1;
        p.store(4, 3);
        p.store(S_ENABLE, 2);
        p.store(S_THRESHOLD, 3);
        assert!(!p.irq(1));
        p.store(S_THRESHOLD, 2);
        assert!(p.irq(1));
    }
}
