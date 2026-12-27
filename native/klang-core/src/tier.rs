//! One sample-clock envelope shared by every rack, including outgoing slots.
//! Retargeting starts at the last rendered gain even in a three-way reversal.
use crate::abi::KlangCapabilityTier as Tier;
use crate::rt::QUANTUM;

/// 40 ms, rounded up to a whole quantum. Integer math avoids an extra
/// block at 48 kHz from rounding 40 * 0.001 in single precision.
pub(crate) fn fade_quanta(rate: u32) -> u32 {
    rate.div_ceil(25 * QUANTUM as u32).max(1)
}

impl Tier {
    pub fn voice_budget(self, capacity: usize) -> usize {
        match self {
            Self::Full => capacity,
            Self::HandheldLite => (capacity / 2).min(40),
            Self::UltraCompact => capacity.min(24),
        }
    }

    pub(crate) fn modulation_interval(self) -> u64 {
        QUANTUM as u64
            * match self {
                Self::Full => 1,
                Self::HandheldLite => 2,
                Self::UltraCompact => 4,
            }
    }

    pub(crate) fn simple(self, distance: f32) -> bool {
        self == Self::UltraCompact || self == Self::HandheldLite && distance > 12.0
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Transition {
    pub target: Tier,
    // Start/end gains within this quantum. Full and Lite are complementary.
    pub full: [f32; 2],
    pub effects: [f32; 2],
    left: u32,
}

impl Transition {
    pub fn new(tier: Tier) -> Self {
        Self {
            target: tier,
            full: [f32::from(tier == Tier::Full); 2],
            effects: [f32::from(tier != Tier::UltraCompact); 2],
            left: 0,
        }
    }

    pub fn set(&mut self, tier: Tier, rate: u32) {
        if tier != self.target {
            self.target = tier;
            self.left = fade_quanta(rate);
            // When all racks are dry, bring up only the requested network.
            if self.effects[1] == 0.0 {
                self.full = [f32::from(tier == Tier::Full); 2];
            }
        }
    }

    pub fn advance(&mut self) {
        let follow = |[_, current]: [f32; 2], goal: f32| {
            let next = match self.left {
                0 => current,
                1 => goal,
                n => current + (goal - current) / n as f32,
            };
            [current, next]
        };
        let wet = self.target != Tier::UltraCompact;
        // During a fade to dry, keep the current reverb balance.
        self.full = follow(
            self.full,
            if wet {
                f32::from(self.target == Tier::Full)
            } else {
                self.full[1]
            },
        );
        self.effects = follow(self.effects, f32::from(wet));
        self.left = self.left.saturating_sub(1);
    }
}
