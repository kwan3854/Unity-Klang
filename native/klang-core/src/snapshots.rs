//! Automatable parameters and snapshots (section 5.2).
//!
//! Every `KLANG_PARAM` address maps to one entry of a dense table. The base value ramps on its own;
//! active snapshots are blended over it:
//!
//! ```text
//! value = (1 - W) * base + sum(w_i * snapshot_i)     W = sum(w_i), scaled down to 1 if larger
//! ```
//!
//! Values are computed for quantum edges and the modules interpolate in between. Snapshot weights
//! are functions of the sample clock, so they are exact however late they are looked at.

use crate::abi::*;
use crate::dsp::Fade;
use crate::graph::Graph;
use crate::parts::Features;
use crate::rt::{QUANTUM, at, limit, quanta};
use alloc::boxed::Box;
float_math!();

const BUSES: usize = KLANG_MAX_BUSES as usize;
const SLOTS: usize = KLANG_MAX_DSP_SLOTS as usize;
const SNAPSHOTS: usize = KLANG_MAX_SNAPSHOTS as usize;
const BUS_FIELDS: usize = 3;
/// `p[0..16]` and wet.
const DSP_FIELDS: usize = KLANG_DSP_PARAM_COUNT as usize + 1;
const SEND_BASE: usize = BUSES * BUS_FIELDS;
const DSP_BASE: usize = SEND_BASE + BUSES * BUSES;
const ENGINE_BASE: usize = DSP_BASE + BUSES * SLOTS * DSP_FIELDS;
const RTPC_BASE: usize = ENGINE_BASE + 3;
const HDR_BASE: usize = RTPC_BASE + KLANG_MAX_RTPCS as usize;
const HDR_FIELDS: usize = 3;
/// Entries of the parameter table.
pub const PARAMS: usize = HDR_BASE + HDR_FIELDS;
/// Shortest change of an effect. A filter that rings at the frequency it hears clicks if its
/// resonance changes faster.
const SHORTEST_MS: f32 = 5.0;

/// Where one table entry belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Bus {
        bus: usize,
        field: u32,
    },
    Send {
        bus: usize,
        to: usize,
    },
    Dsp {
        bus: usize,
        slot: usize,
        field: u32,
    },
    Engine {
        field: u32,
    },
    /// Value of a global RTPC before it seeks.
    Rtpc {
        index: usize,
    },
    Hdr {
        field: u32,
    },
}

impl Target {
    /// Decodes `KLANG_PARAM(target, bus, slot, index)`. The slot of a send is its destination bus.
    pub fn from_abi(param: u32) -> Option<Self> {
        let [field, slot, bus, target] = param.to_le_bytes().map(u32::from);
        let bus_ok = bus < KLANG_MAX_BUSES;
        let (bus, slot) = (bus as usize, slot as usize);
        match target {
            KLANG_TARGET_BUS if bus_ok && slot == 0 && field < BUS_FIELDS as u32 => {
                Some(Self::Bus { bus, field })
            }
            KLANG_TARGET_SEND if bus_ok && slot < BUSES && field == 0 => {
                Some(Self::Send { bus, to: slot })
            }
            KLANG_TARGET_DSP if bus_ok && slot < SLOTS && field < DSP_FIELDS as u32 => {
                Some(Self::Dsp { bus, slot, field })
            }
            KLANG_TARGET_ENGINE if bus == 0 && slot == 0 && field < 3 => {
                Some(Self::Engine { field })
            }
            KLANG_TARGET_RTPC if bus == 0 && slot == 0 => Some(Self::Rtpc {
                index: field as usize,
            }),
            KLANG_TARGET_HDR if bus == 0 && slot == 0 && field < HDR_FIELDS as u32 => {
                Some(Self::Hdr { field })
            }
            _ => None,
        }
    }

    /// Values the control thread accepts for it at the moment.
    pub fn accepted(self, graph: &Graph, features: &Features) -> (f32, f32) {
        let kind = match self {
            Self::Dsp { bus, slot, .. } => graph.kind(bus, slot),
            // A snapshot may name an RTPC before it is defined.
            Self::Rtpc { index } => {
                let range = features.modulation.global_range(index);
                return range.unwrap_or((f32::MIN, f32::MAX));
            }
            _ => KLANG_DSP_NONE,
        };
        target_range(self, kind)
    }

    /// Whether there is anything at this address that could be moved now.
    pub fn exists(self, graph: &Graph, features: &Features) -> bool {
        match self {
            Self::Bus { bus, .. } => graph.is_active(bus as u32),
            Self::Send { bus, to } => graph.has_send(bus, to),
            Self::Dsp { bus, slot, .. } => graph.kind(bus, slot) != KLANG_DSP_NONE,
            Self::Engine { .. } => true,
            Self::Rtpc { index } => features.modulation.global_range(index).is_some(),
            Self::Hdr { .. } => features.hdr.is_configured(),
        }
    }

    /// Index in the parameter table.
    pub fn index(self) -> usize {
        match self {
            Self::Bus { bus, field } => bus * BUS_FIELDS + field as usize,
            Self::Send { bus, to } => SEND_BASE + bus * BUSES + to,
            Self::Dsp { bus, slot, field } => {
                DSP_BASE + (bus * SLOTS + slot) * DSP_FIELDS + field as usize
            }
            Self::Engine { field } => ENGINE_BASE + field as usize,
            Self::Rtpc { index } => RTPC_BASE + index,
            Self::Hdr { field } => HDR_BASE + field as usize,
        }
    }

    fn from_index(index: usize) -> Self {
        if index < SEND_BASE {
            return Self::Bus {
                bus: index / BUS_FIELDS,
                field: (index % BUS_FIELDS) as u32,
            };
        }
        if index < DSP_BASE {
            let index = index - SEND_BASE;
            return Self::Send {
                bus: index / BUSES,
                to: index % BUSES,
            };
        }
        if index < ENGINE_BASE {
            let index = index - DSP_BASE;
            let place = index / DSP_FIELDS;
            return Self::Dsp {
                bus: place / SLOTS,
                slot: place % SLOTS,
                field: (index % DSP_FIELDS) as u32,
            };
        }
        if index < RTPC_BASE {
            return Self::Engine {
                field: (index - ENGINE_BASE) as u32,
            };
        }
        if index < HDR_BASE {
            return Self::Rtpc {
                index: index - RTPC_BASE,
            };
        }
        Self::Hdr {
            field: (index - HDR_BASE) as u32,
        }
    }
}

/// Bit `i` is set if `p[i]` of this module is a frequency, which moves in octaves.
fn frequencies(kind: u32) -> u32 {
    match kind {
        KLANG_DSP_EQ4 => 0x1111 << KLANG_EQ_P_FREQ_HZ,
        KLANG_DSP_COMPRESSOR => 1 << KLANG_COMP_P_KEY_HPF_HZ,
        KLANG_DSP_GATE => 1 << KLANG_GATE_P_KEY_HPF_HZ,
        KLANG_DSP_DUCKER => 1 << KLANG_DUCK_P_KEY_HPF_HZ,
        KLANG_DSP_REVERB => 1 << KLANG_REVERB_P_LOW_CUT_HZ,
        KLANG_DSP_DELAY => 1 << KLANG_DELAY_P_LOWPASS_HZ | 1 << KLANG_DELAY_P_HIGHPASS_HZ,
        KLANG_DSP_SATURATOR => 1 << KLANG_SAT_P_TONE_HZ,
        KLANG_DSP_RADIO => {
            1 << KLANG_RADIO_P_LOW_HZ | 1 << KLANG_RADIO_P_HIGH_HZ | 1 << KLANG_RADIO_P_HOLD_RATE_HZ
        }
        _ => 0,
    }
}

/// Accepted range of `p[index]`, or of wet for index 16.
pub fn range(kind: u32, index: u32) -> (f32, f32) {
    const LEVEL: (f32, f32) = (-144.0, 24.0);
    const HZ: (f32, f32) = (0.0, 96_000.0);
    const MS: (f32, f32) = (0.0, 10_000.0);
    const UNIT: (f32, f32) = (0.0, 1.0);
    const GAIN: (f32, f32) = (0.0, 4.0);
    if index == KLANG_DSP_P_WET {
        return UNIT;
    }
    let ranges: &[(f32, f32)] = match kind {
        KLANG_DSP_EQ4 => match index % KLANG_EQ_P_STRIDE {
            KLANG_EQ_P_FREQ_HZ => &[HZ; 16],
            KLANG_EQ_P_GAIN_DB => &[(-48.0, 48.0); 16],
            KLANG_EQ_P_Q => &[(0.0, 100.0); 16],
            _ => &[],
        },
        KLANG_DSP_COMPRESSOR => &[
            LEVEL,
            (1.0, 1000.0),
            (0.0, 48.0),
            MS,
            MS,
            MS,
            (-48.0, 48.0),
            HZ,
            MS,
        ],
        KLANG_DSP_GATE => &[LEVEL, (0.0, 60.0), (-144.0, 0.0), MS, MS, MS, HZ],
        KLANG_DSP_DUCKER => &[LEVEL, (-144.0, 0.0), MS, MS, MS, HZ],
        KLANG_DSP_REVERB => &[
            (0.0, 60.0),
            (0.0, 250.0),
            (0.25, 2.0),
            UNIT,
            HZ,
            GAIN,
            GAIN,
            UNIT,
            (0.0, 2.0),
            UNIT,
        ],
        KLANG_DSP_DELAY => &[
            (0.0, 2000.0),
            (0.0, 2000.0),
            (0.0, 0.98),
            HZ,
            HZ,
            (0.0, 48.0),
            (0.0, 10.0),
            (0.0, 20.0),
            (0.0, 64.0),
        ],
        KLANG_DSP_SATURATOR => &[(-24.0, 48.0), (-1.0, 1.0), (-48.0, 24.0), HZ],
        KLANG_DSP_RADIO => &[HZ, HZ, (1.0, 32.0), HZ, LEVEL, (0.0, 48.0)],
        KLANG_DSP_CHORUS => &[
            (0.0, 20.0),
            (0.0, 10.0),
            (0.0, 40.0),
            (-0.95, 0.95),
            (0.0, 360.0),
        ],
        _ => &[],
    };
    // A field without a meaning may hold any finite number.
    ranges
        .get(index as usize)
        .copied()
        .unwrap_or((f32::MIN, f32::MAX))
}

/// Accepted range of an addressed parameter; `kind` is the module in the slot, if it is one.
pub fn target_range(target: Target, kind: u32) -> (f32, f32) {
    match target {
        Target::Bus { field, .. } => match field {
            KLANG_BUS_P_GAIN => (0.0, 4.0),
            KLANG_BUS_P_WIDTH => (0.0, 2.0),
            _ => (-1.0, 1.0),
        },
        Target::Send { .. } => (0.0, 4.0),
        Target::Dsp { field, .. } => range(kind, field),
        Target::Engine { field } => match field {
            KLANG_ENGINE_P_MASTER_GAIN => (0.0, 4.0),
            KLANG_ENGINE_P_LIMITER_CEILING_DB => (-12.0, -0.3),
            _ => (10.0, 1000.0),
        },
        Target::Rtpc { .. } => (f32::MIN, f32::MAX),
        Target::Hdr { field } => match field {
            KLANG_HDR_P_WINDOW_TOP_DB => (-60.0, 0.0),
            KLANG_HDR_P_WINDOW_SIZE_DB => (12.0, 96.0),
            _ => (0.0, 1.0),
        },
    }
}

/// The parameters one snapshot sets: table index and value.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub entries: Box<[(u16, f32)]>,
}

/// Weight of a snapshot as a function of time.
#[derive(Clone, Copy, Debug)]
struct Weight {
    from: f32,
    to: f32,
    start: u64,
    frames: f32,
    curve: Fade,
}

impl Default for Weight {
    fn default() -> Self {
        Self {
            from: 0.0,
            to: 0.0,
            start: 0,
            frames: 1.0,
            curve: Fade::Linear,
        }
    }
}

impl Weight {
    fn at(&self, sample: u64) -> f32 {
        let elapsed = sample.saturating_sub(self.start) as f32;
        self.from + (self.to - self.from) * self.curve.gain(elapsed / self.frames)
    }

    fn moving(&self, sample: u64) -> bool {
        self.from != self.to && (sample.saturating_sub(self.start) as f32) < self.frames
    }
}

/// Buses and modules with changed values since they were last looked at.
#[derive(Clone, Copy, Debug)]
pub struct Changes {
    /// Bit per slot.
    pub dsp: [u8; BUSES],
    pub engine: bool,
}

/// The table on the audio thread.
#[derive(Debug)]
pub struct Params {
    sample_rate: f32,
    /// Value without snapshots, its ramp target and the quanta left to get there.
    base: Box<[f32]>,
    target: Box<[f32]>,
    left: Box<[u32]>,
    /// Table indices that are ramping: the first `ramping` entries.
    active: Box<[u16]>,
    ramping: usize,
    /// What the modules use.
    value: Box<[f32]>,
    kinds: Box<[[u32; SLOTS]; BUSES]>,
    weights: Box<[Weight; SNAPSHOTS]>,
    /// Snapshots with a weight now, or in the last quantum.
    engaged: u64,
    /// The snapshots or a base value under them changed since the last blend.
    stale: bool,
    /// Weighted sum and weight per entry while blending; zero in between.
    sums: Box<[[f32; 2]]>,
    changes: Changes,
}

impl Params {
    pub fn new(sample_rate: f32) -> Self {
        let mut value = vec![0f32; PARAMS].into_boxed_slice();
        for (index, value) in value.iter_mut().enumerate() {
            *value = match Target::from_index(index) {
                Target::Bus { field, .. } if field != KLANG_BUS_P_BALANCE => 1.0,
                Target::Dsp { field, .. } if field == KLANG_DSP_P_WET => 1.0,
                Target::Engine { field } => match field {
                    KLANG_ENGINE_P_MASTER_GAIN => 1.0,
                    KLANG_ENGINE_P_LIMITER_CEILING_DB => -0.3,
                    _ => 80.0,
                },
                Target::Hdr { field } => match field {
                    KLANG_HDR_P_WINDOW_TOP_DB => -14.0,
                    KLANG_HDR_P_WINDOW_SIZE_DB => 40.0,
                    _ => 1.0,
                },
                _ => 0.0,
            };
        }
        Self {
            sample_rate,
            base: value.clone(),
            target: value.clone(),
            left: vec![0; PARAMS].into_boxed_slice(),
            active: vec![0; PARAMS].into_boxed_slice(),
            ramping: 0,
            value,
            kinds: Box::new([[KLANG_DSP_NONE; SLOTS]; BUSES]),
            weights: Box::new([Weight::default(); SNAPSHOTS]),
            engaged: 0,
            stale: false,
            sums: vec![[0.0; 2]; PARAMS].into_boxed_slice(),
            changes: Changes {
                dsp: [0; BUSES],
                engine: true,
            },
        }
    }

    pub const HEAP_BYTES: usize = PARAMS * (4 + 4 + 4 + 2 + 4 + 8)
        + size_of::<[[u32; SLOTS]; BUSES]>()
        + size_of::<[Weight; SNAPSHOTS]>();

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    #[inline]
    pub fn get(&self, target: Target) -> f32 {
        at(&self.value, target.index())
    }

    /// Current values of one module, wet last.
    #[inline]
    pub fn module(&self, bus: usize, slot: usize) -> ([f32; 16], f32) {
        let first = Target::Dsp {
            bus,
            slot,
            field: 0,
        }
        .index();
        let values = self.value.get(first..).unwrap_or_default();
        (
            values.first_chunk().copied().unwrap_or_default(),
            at(values, 16),
        )
    }

    /// Slots with changed values since the last call.
    pub fn take_changes(&mut self) -> Changes {
        core::mem::replace(
            &mut self.changes,
            Changes {
                dsp: [0; BUSES],
                engine: false,
            },
        )
    }

    fn mark(&mut self, index: usize) {
        match Target::from_index(index) {
            Target::Dsp { bus, slot, .. } => {
                if let Some(slots) = self.changes.dsp.get_mut(bus) {
                    *slots |= 1u8.checked_shl(slot as u32).unwrap_or(0);
                }
            }
            Target::Engine { .. } => self.changes.engine = true,
            // Buses, sends, RTPCs and the HDR window read their values every quantum.
            _ => {}
        }
    }

    /// Announces which module a slot holds, which decides how its values interpolate.
    pub fn set_kind(&mut self, bus: usize, slot: usize, kind: u32) {
        if let Some(entry) = self
            .kinds
            .get_mut(bus)
            .and_then(|slots| slots.get_mut(slot))
        {
            *entry = kind;
        }
        self.stale = true;
    }

    fn is_frequency(&self, index: usize) -> bool {
        match Target::from_index(index) {
            Target::Dsp { bus, slot, field } => {
                let kind = self
                    .kinds
                    .get(bus)
                    .map_or(KLANG_DSP_NONE, |slots| at(slots, slot));
                frequencies(kind).checked_shr(field).unwrap_or(0) & 1 != 0
            }
            _ => false,
        }
    }

    /// Moves the base value to `value` over `ramp_ms`, starting with the next quantum. 0 jumps as
    /// fast as it can without a click: one quantum for a gain, [`SHORTEST_MS`] for an effect.
    pub fn set(&mut self, target: Target, value: f32, ramp_ms: f32) {
        let index = target.index();
        let (Some(goal), Some(left)) = (self.target.get_mut(index), self.left.get_mut(index))
        else {
            return;
        };
        *goal = value;
        let running = *left > 0;
        let shortest = match target {
            Target::Dsp { .. } => SHORTEST_MS,
            _ => 0.0,
        };
        *left = quanta(ramp_ms.max(shortest), self.sample_rate).max(1);
        if !running && let Some(entry) = self.active.get_mut(self.ramping) {
            *entry = index as u16;
            self.ramping += 1;
        }
    }

    /// Sets the base value at once, for a module that is not audible yet.
    pub fn jump(&mut self, target: Target, value: f32) {
        let index = target.index();
        // A ramp still in the active list ends on this value in the next quantum.
        for table in [&mut self.base, &mut self.target, &mut self.value] {
            if let Some(entry) = table.get_mut(index) {
                *entry = value;
            }
        }
        self.mark(index);
        self.stale = true;
    }

    /// Moves the weight of `snapshot` to `weight` from the exact sample `start` on.
    pub fn apply(
        &mut self,
        snapshot: usize,
        now: u64,
        start: u64,
        change: &KlangSnapshotTransition,
    ) {
        let Some(entry) = self.weights.get_mut(snapshot) else {
            return;
        };
        *entry = Weight {
            from: entry.at(start.max(now)),
            to: limit(change.weight, 0.0, 1.0),
            start: start.max(now),
            frames: (limit(change.duration_ms, SHORTEST_MS, 3.6e6) * 0.001 * self.sample_rate)
                .max(QUANTUM as f32),
            curve: Fade::from_abi(change.curve).unwrap_or(Fade::Linear),
        };
        self.engaged |= 1u64.checked_shl(snapshot as u32).unwrap_or(0);
        self.stale = true;
    }

    /// The definition of a snapshot changed.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    /// Computes every value for the edge `end`. `snapshots` finds a definition.
    pub fn advance<'a>(&mut self, end: u64, snapshots: impl Fn(usize) -> Option<&'a Snapshot>) {
        let mut slot = 0;
        while slot < self.ramping {
            let index = usize::from(at(&self.active, slot));
            let octaves = self.is_frequency(index);
            let (Some(base), Some(left)) = (self.base.get_mut(index), self.left.get_mut(index))
            else {
                break;
            };
            let goal = at(&self.target, index);
            if *left > 1 {
                let share = 1.0 / *left as f32;
                *base = if octaves && *base > 0.0 && goal > 0.0 {
                    *base * (goal / *base).powf(share)
                } else {
                    *base + (goal - *base) * share
                };
                *left -= 1;
                slot += 1;
            } else {
                *base = goal;
                *left = 0;
                self.ramping -= 1;
                let last = at(&self.active, self.ramping);
                if let Some(entry) = self.active.get_mut(slot) {
                    *entry = last;
                }
            }
            let base = *base;
            if self.engaged == 0
                && let Some(value) = self.value.get_mut(index)
            {
                *value = base;
            }
            self.mark(index);
            self.stale = true;
        }
        if self.engaged != 0 {
            self.blend(end, snapshots);
        }
    }

    fn blend<'a>(&mut self, end: u64, snapshots: impl Fn(usize) -> Option<&'a Snapshot>) {
        let engaged = |mask: u64| (0..SNAPSHOTS).filter(move |index| mask >> index & 1 != 0);
        let moving = engaged(self.engaged).any(|index| {
            self.weights
                .get(index)
                .is_some_and(|weight| weight.moving(end.saturating_sub(QUANTUM as u64)))
        });
        if !moving && !self.stale {
            return;
        }
        self.stale = false;
        // Back to the base first, because a snapshot may have let go of some entries.
        self.value.copy_from(&self.base);
        let mask = self.engaged;
        for index in engaged(mask) {
            let weight = at_weight(&self.weights, index, end);
            let Some(snapshot) = snapshots(index) else {
                continue;
            };
            for (entry, value) in &snapshot.entries {
                let entry = usize::from(*entry);
                let value = if self.is_frequency(entry) {
                    value.max(1.0).log2()
                } else {
                    *value
                };
                if let Some([sum, total]) = self.sums.get_mut(entry) {
                    *sum += weight * value;
                    *total += weight;
                }
            }
        }
        for index in engaged(mask) {
            let weight = at_weight(&self.weights, index, end);
            if let Some(snapshot) = snapshots(index) {
                for (entry, _) in &snapshot.entries {
                    let entry = usize::from(*entry);
                    let sums = self.sums.get_mut(entry).map(core::mem::take);
                    // Taken by the first snapshot that lists it; the others find zero.
                    if let Some([sum, total]) = sums.filter(|sums| sums[1] > 0.0) {
                        let octaves = self.is_frequency(entry);
                        let base = at(&self.base, entry);
                        let base = if octaves { base.max(1.0).log2() } else { base };
                        let scale = 1.0 / total.max(1.0);
                        let mixed = (1.0 - total * scale) * base + sum * scale;
                        if let Some(value) = self.value.get_mut(entry) {
                            *value = if octaves { mixed.exp2() } else { mixed };
                        }
                    }
                    self.mark(entry);
                }
            }
            if weight == 0.0
                && !self
                    .weights
                    .get(index)
                    .is_some_and(|w| w.moving(end) || w.to > 0.0)
            {
                self.engaged &= !1u64.checked_shl(index as u32).unwrap_or(0);
            }
        }
    }
}

fn at_weight(weights: &[Weight; SNAPSHOTS], index: usize, sample: u64) -> f32 {
    weights.get(index).map_or(0.0, |weight| weight.at(sample))
}

/// `copy_from_slice` without its panic.
trait CopyFrom {
    fn copy_from(&mut self, from: &[f32]);
}

impl CopyFrom for [f32] {
    fn copy_from(&mut self, from: &[f32]) {
        self.iter_mut().zip(from).for_each(|(y, x)| *y = *x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAIN: Target = Target::Bus {
        bus: 3,
        field: KLANG_BUS_P_GAIN,
    };
    const CUTOFF: Target = Target::Dsp {
        bus: 3,
        slot: 2,
        field: KLANG_EQ_P_FREQ_HZ,
    };

    #[test]
    fn every_address_maps_to_its_own_entry_and_back() {
        let mut seen = vec![false; PARAMS];
        // One step past the last valid value of every byte, and the extremes.
        let bytes = |last: u8| (0..=last + 1).chain([127, 128, 255]);
        let params = bytes(6).flat_map(|target| {
            bytes(31).flat_map(move |bus| {
                bytes(31).flat_map(move |slot| {
                    (0..=255).map(move |field| u32::from_le_bytes([field, slot, bus, target]))
                })
            })
        });
        for target in params.filter_map(Target::from_abi) {
            let index = target.index();
            assert_eq!(Target::from_index(index), target);
            assert!(!core::mem::replace(&mut seen[index], true), "{target:?}");
        }
        assert!(seen.iter().all(|x| *x));
    }

    #[test]
    fn ramps_take_their_time_and_frequencies_move_in_octaves() {
        let mut params = Params::new(48_000.0);
        params.set_kind(3, 2, KLANG_DSP_EQ4);
        params.jump(CUTOFF, 100.0);
        params.jump(GAIN, 1.0);
        // 10.67 ms are 8 quanta.
        params.set(CUTOFF, 1600.0, 10.66);
        params.set(GAIN, 0.0, 10.66);
        for quantum in 1..=8 {
            params.advance(quantum * 64, |_| None);
            let t = quantum as f32 / 8.0;
            assert!((params.get(GAIN) - (1.0 - t)).abs() < 1e-5);
            assert!((params.get(CUTOFF) / (100.0 * 16f32.powf(t)) - 1.0).abs() < 1e-3);
        }
        assert_eq!(params.ramping, 0);
        assert_eq!(params.take_changes().dsp[3], 1 << 2);
        params.advance(1000, |_| None);
        assert_eq!(params.take_changes().dsp[3], 0);
    }

    #[test]
    fn snapshots_blend_by_weight_from_the_exact_sample() {
        let mut params = Params::new(48_000.0);
        params.set_kind(3, 2, KLANG_DSP_EQ4);
        params.jump(GAIN, 0.8);
        params.jump(CUTOFF, 200.0);
        let other = Target::Bus { bus: 9, field: 0 };
        let snapshots = [
            Snapshot {
                entries: Box::new([(GAIN.index() as u16, 0.2), (CUTOFF.index() as u16, 3200.0)]),
            },
            Snapshot {
                entries: Box::new([(GAIN.index() as u16, 0.0)]),
            },
        ];
        let find = |index: usize| snapshots.get(index);
        let change = |weight| KlangSnapshotTransition {
            weight,
            duration_ms: 100.0, // 4800 frames
            curve: KLANG_FADE_LINEAR,
            ..Default::default()
        };
        params.apply(0, 0, 1_000, &change(1.0));
        let mut end = 0;
        let mut go = |params: &mut Params, to: u64| {
            while end < to {
                end += 64;
                params.advance(end, find);
            }
            end
        };
        let end = go(&mut params, 3_392);
        let w = (end - 1_000) as f32 / 4_800.0;
        assert!((params.get(GAIN) - (0.8 * (1.0 - w) + 0.2 * w)).abs() < 1e-5);
        assert!((params.get(CUTOFF) / (200.0 * 16f32.powf(w)) - 1.0).abs() < 1e-3);
        assert_eq!(params.get(other), 1.0, "unlisted parameters stay");
        // Two full weights share the parameter equally.
        params.apply(1, end, 0, &change(1.0));
        go(&mut params, 12_800);
        assert!((params.get(GAIN) - 0.1).abs() < 1e-6);
        // The base moves underneath and comes back when both let go.
        params.set(GAIN, 0.5, 0.0);
        let end = go(&mut params, 12_864);
        assert!((params.get(GAIN) - 0.1).abs() < 1e-6);
        params.apply(0, end, 0, &change(0.0));
        params.apply(1, end, 0, &change(0.0));
        go(&mut params, 25_600);
        assert!((params.get(GAIN) - 0.5).abs() < 1e-6);
        assert!((params.get(CUTOFF) - 200.0).abs() < 1e-2);
        assert_eq!(params.engaged, 0);
    }
}
