//! Modulation (SPEC 04 sections 5.4 to 5.7): RTPCs that move at their own speed, LFOs, random
//! offsets, envelopes, and the routes from them to the parameters of voices. It runs on the audio
//! clock, so frames of the game do not matter.
//!
//! Curves, routes and modulators lie in [`Shared`] tables of atomics. The control thread writes them
//! and the audio thread reads them in place, so loading a bank sends no message per curve. A route
//! is never overwritten while an instance can reach it; `instances` keeps count. A curve or a
//! modulator may change under a playing voice, which then takes over the new values.
//!
//! Every value is computed for the end of the quantum, because lanes and playheads move there in a
//! straight line from where they were.

use crate::abi::*;
use crate::parts::{Desk, Extra, Outcome, Place, check};
use crate::rt::{Block, QUANTUM, at, limit};
use crate::seat::{Part, Supply};
use crate::snapshots::{Params, Target};
use crate::spatial_stage::Placement;
use crate::valid;
use crate::voice::{NEVER, generation_of, slot_of};
use alloc::boxed::Box;
use alloc::sync::Arc;
#[cfg(test)]
use alloc::vec::Vec;
use core::f32::consts::TAU;
use core::sync::atomic::{AtomicU32, Ordering};
float_math!();

pub const CAPABILITIES: u32 = KLANG_CAP_MODULATION;

const CURVES: usize = KLANG_MAX_CURVES as usize;
const POINTS: usize = KLANG_CURVE_POINTS as usize;
const RTPCS: usize = KLANG_MAX_RTPCS as usize;
const MODULATORS: usize = KLANG_MAX_MODULATORS as usize;
const INSTANCES: usize = KLANG_MAX_INSTANCES as usize;
/// Routes of all events together.
pub(crate) const ROUTES: usize = 16_384;
/// What one instance can hold.
pub(crate) const OWN_RTPCS: usize = KLANG_MAX_INSTANCE_RTPCS as usize;
pub(crate) const OWN_MODULATORS: usize = KLANG_MAX_INSTANCE_MODULATORS as usize;
const OWN_ROUTES: usize = KLANG_MAX_ROUTES as usize;
/// Virtual voices refresh everything but their pitch this often, in frames.
const TICK: u64 = 256;
/// A corner moves by so many octaves in a quantum at most. Faster, its filter would click.
const CORNER_STEP: f32 = 2.0;
/// Marks an RTPC of the engine among the places of an instance, or a source without a place.
const NOWHERE: u8 = u8::MAX;

/// The instance bits of the `user_data` that `KLANG_INSTANCE_VOICE` builds.
const INSTANCE_BITS: u64 = (1 << 48) - 1;

/// Table index of an instance id; it may be out of range.
#[inline]
pub(crate) fn index_of(instance: KlangInstanceId) -> usize {
    (instance as u16 as usize).wrapping_sub(1)
}

/// Splits the `user_data` of a voice into its instance and its layer.
#[inline]
pub(crate) fn split(member: u64) -> (KlangInstanceId, u32) {
    (member & INSTANCE_BITS, (member >> 56) as u32)
}

// ---- Tables of both threads ---------------------------------------------------------------------

const WAVE_WORDS: usize = 16;

/// A route as it is stored: ready for use, without a division left to do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Route {
    /// Kind and index of the source, target and curve.
    names: u32,
    layers: u32,
    /// Source value at the first curve point, and curve points per unit from there.
    start: f32,
    slope: f32,
    scale: f32,
    offset: f32,
}

const LINEAR: u32 = KLANG_MAX_CURVES;

impl Route {
    pub(crate) const WORDS: usize = 6;

    /// Compiles a route that `valid::route` accepts.
    pub(crate) fn new(from: &KlangModRoute) -> Self {
        let curve = from.curve.min(LINEAR);
        let width = from.curve_max - from.curve_min;
        let slope = (POINTS - 1) as f32 / width;
        Self {
            names: from.source >> 24
                | (from.source & 0xFF) << 2
                | (from.target & 15) << 10
                | curve << 14,
            layers: from.layer_mask,
            start: from.curve_min,
            // A range too narrow for a float is a step.
            slope: if curve == LINEAR {
                0.0
            } else {
                limit(slope, -1e30, 1e30)
            },
            scale: from.scale,
            offset: from.offset,
        }
    }

    #[inline]
    pub(crate) fn kind(&self) -> u32 {
        self.names & 3
    }

    /// Id of the RTPC or modulator, or the built-in value.
    #[inline]
    pub(crate) fn source(&self) -> usize {
        (self.names >> 2 & 0xFF) as usize
    }

    #[inline]
    fn target(&self) -> u32 {
        self.names >> 10 & 15
    }

    #[inline]
    fn curve(&self) -> u32 {
        self.names >> 14
    }

    /// Whether a running instance may go on with `other` in this place: the same source moves the
    /// same thing in the same layers, only by other amounts.
    pub(crate) fn may_become(&self, other: &Self) -> bool {
        (self.names ^ other.names) & 0x3FFF == 0 && self.layers == other.layers
    }

    pub(crate) fn words(&self) -> [u32; Self::WORDS] {
        [
            self.names,
            self.layers,
            self.start.to_bits(),
            self.slope.to_bits(),
            self.scale.to_bits(),
            self.offset.to_bits(),
        ]
    }

    #[inline]
    fn from_words(words: [u32; Self::WORDS]) -> Self {
        let [names, layers, start, slope, scale, offset] = words;
        let [start, slope, scale, offset] = [start, slope, scale, offset].map(f32::from_bits);
        Self {
            names,
            layers,
            start,
            slope,
            scale,
            offset,
        }
    }
}

/// A modulator with its times in frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Wave {
    kind: u32,
    shape: u32,
    flags: u32,
    seed: u32,
    rate_hz: f32,
    depth: f32,
    phase: f32,
    width: f32,
    delay: f32,
    attack: f32,
    hold: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl Wave {
    fn new(from: &KlangModulatorDesc, id: u32, sample_rate: f32) -> Self {
        let frames = |ms: f32| ms * 0.001 * sample_rate;
        Self {
            kind: from.kind,
            shape: from.waveform,
            flags: from.flags,
            // Two modulators of one instance differ even if nobody gave them seeds.
            seed: from.seed ^ id.wrapping_mul(0x9E37_79B1),
            rate_hz: from.rate_hz,
            depth: from.depth,
            phase: from.phase,
            width: from.pulse_width,
            delay: frames(from.delay_ms),
            attack: frames(from.attack_ms),
            hold: frames(from.hold_ms),
            decay: frames(from.decay_ms),
            sustain: from.sustain,
            release: frames(from.release_ms),
        }
    }

    fn words(&self) -> [u32; WAVE_WORDS] {
        [
            self.kind,
            self.shape,
            self.flags,
            self.seed,
            self.rate_hz.to_bits(),
            self.depth.to_bits(),
            self.phase.to_bits(),
            self.width.to_bits(),
            self.delay.to_bits(),
            self.attack.to_bits(),
            self.hold.to_bits(),
            self.decay.to_bits(),
            self.sustain.to_bits(),
            self.release.to_bits(),
            0,
            0,
        ]
    }
}

/// A modulator in the shared table. Only what its kind needs is read.
#[derive(Clone, Copy, Debug)]
struct Cells<'a>(&'a [AtomicU32; WAVE_WORDS]);

#[inline(always)]
fn word(cell: &AtomicU32) -> u32 {
    cell.load(Ordering::Relaxed)
}

#[inline(always)]
fn real(cell: &AtomicU32) -> f32 {
    f32::from_bits(word(cell))
}

impl Cells<'_> {
    #[inline(always)]
    fn runs_free(self) -> bool {
        let [_, _, flags, ..] = self.0;
        word(flags) & KLANG_MODULATOR_FLAG_FREE_RUN != 0
    }

    /// Value `t` frames after the start, before the release.
    fn envelope(self, t: f32) -> f32 {
        let [.., delay, attack, hold, decay, sustain, _, _, _] = self.0;
        let t = t - real(delay);
        if t < 0.0 {
            return 0.0;
        }
        let attack = real(attack);
        if t < attack {
            return t / attack;
        }
        let t = t - attack - real(hold);
        if t < 0.0 {
            return 1.0;
        }
        let (decay, sustain) = (real(decay), real(sustain));
        if t < decay {
            return 1.0 + (sustain - 1.0) * t / decay;
        }
        sustain
    }

    /// Output at sample `now` for an instance that began at `start` and let go at `released`.
    #[inline]
    fn at(self, now: u64, start: u64, released: u64, seed: u32, second: f64) -> f32 {
        let [kind, _, _, _, _, depth, .., release, _, _] = self.0;
        let t = now.saturating_sub(start) as f32;
        let value = match word(kind) {
            KLANG_MODULATOR_LFO => {
                let phase = self.cycles(now, start, second);
                self.begins(t) * self.lfo(phase, seed)
            }
            KLANG_MODULATOR_RANDOM => hash(self.seed(seed), 0),
            KLANG_MODULATOR_ENVELOPE if now < released => self.envelope(t),
            KLANG_MODULATOR_ENVELOPE => {
                let level = self.envelope(released.saturating_sub(start) as f32);
                let (gone, release) = ((now - released) as f32, real(release));
                if gone < release {
                    level * (1.0 - gone / release)
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        real(depth) * value
    }

    /// Fade-in of an oscillator, `t` frames after the start.
    #[inline(always)]
    fn begins(self, t: f32) -> f32 {
        let [_, _, _, _, _, _, _, _, delay, attack, ..] = self.0;
        let (delay, attack) = (real(delay), real(attack));
        if delay + attack > 0.0 {
            limit((t - delay) / attack.max(1.0), 0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Turns of the oscillator. From the 64-bit clock, so it never drifts.
    #[inline(always)]
    fn cycles(self, now: u64, start: u64, second: f64) -> f64 {
        let [_, _, _, _, rate, _, phase, ..] = self.0;
        let since = if self.runs_free() {
            now
        } else {
            now.saturating_sub(start)
        };
        f64::from(real(phase)) + f64::from(real(rate)) * since as f64 * second
    }

    /// Oscillators that follow the clock agree with each other in every instance.
    fn seed(self, instance: u32) -> u64 {
        let [kind, _, _, seed, ..] = self.0;
        let shared = self.runs_free() && word(kind) == KLANG_MODULATOR_LFO;
        let own = if shared { 0 } else { instance };
        u64::from(own) << 32 | u64::from(word(seed))
    }

    #[inline]
    fn lfo(self, cycles: f64, seed: u32) -> f32 {
        let [_, shape, _, _, _, _, _, width, ..] = self.0;
        // Never negative, so this rounds down.
        let whole = cycles as u64;
        let phase = (cycles - whole as f64) as f32;
        match word(shape) {
            shape @ (KLANG_LFO_SINE | KLANG_LFO_TRIANGLE) => oscillate(shape, phase),
            KLANG_LFO_SQUARE => {
                if phase < real(width) {
                    1.0
                } else {
                    -1.0
                }
            }
            KLANG_LFO_SAW => 2.0 * phase - 1.0,
            KLANG_LFO_SAMPLE_HOLD => hash(self.seed(seed), whole),
            _ => {
                let seed = self.seed(seed);
                let (from, to) = (hash(seed, whole), hash(seed, whole.wrapping_add(1)));
                from + (to - from) * phase * phase * (3.0 - 2.0 * phase)
            }
        }
    }
}

/// The two shapes that also run at audio rate. `phase` in 0..=1.
#[inline(always)]
fn oscillate(shape: u32, phase: f32) -> f32 {
    if shape == KLANG_LFO_SINE {
        // Half a turn on, and folded into a quarter on both sides of 0.
        let t = 0.5 - phase;
        let t = if t.abs() > 0.25 {
            0.5f32.copysign(t) - t
        } else {
            t
        };
        let x = t * TAU;
        let z = x * x;
        let tail = 1.0 / 362_880.0 - z * (1.0 / 39_916_800.0);
        let tail = -1.0 / 5_040.0 + z * tail;
        let tail = -1.0 / 6.0 + z * (1.0 / 120.0 + z * tail);
        x + x * z * tail
    } else {
        let shifted = if phase < 0.25 {
            phase + 0.75
        } else {
            phase - 0.25
        };
        4.0 * (shifted - 0.5).abs() - 1.0
    }
}

/// `splitmix64(seed + step)` in -1..1.
#[inline]
fn hash(seed: u64, step: u64) -> f32 {
    (splitmix64(seed.wrapping_add(step)) >> 40) as f32 * (1.0 / 8_388_608.0) - 1.0
}

/// One output of the generator for the state `x`.
#[inline]
pub(crate) fn splitmix64(x: u64) -> u64 {
    let z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Definitions that the control thread writes and the audio thread reads in place.
#[derive(Debug)]
pub(crate) struct Shared {
    curves: Box<[AtomicU32]>,
    routes: Box<[AtomicU32]>,
    waves: Box<[AtomicU32]>,
}

impl Shared {
    const HEAP_BYTES: usize =
        4 * (CURVES * POINTS + ROUTES * Route::WORDS + MODULATORS * WAVE_WORDS);

    fn new() -> Self {
        let zeros = |count: usize| (0..count).map(|_| AtomicU32::new(0)).collect();
        // A curve that nobody has defined is a straight line from 0 to 1.
        let line = |index: usize| (index % POINTS) as f32 / (POINTS - 1) as f32;
        let curves = (0..CURVES * POINTS).map(|index| AtomicU32::new(line(index).to_bits()));
        Self {
            curves: curves.collect(),
            routes: zeros(ROUTES * Route::WORDS),
            waves: zeros(MODULATORS * WAVE_WORDS),
        }
    }

    fn write(table: &[AtomicU32], first: usize, words: impl IntoIterator<Item = u32>) {
        for (cell, word) in table.iter().skip(first).zip(words) {
            cell.store(word, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    fn read<const N: usize>(table: &[AtomicU32], index: usize) -> Option<[u32; N]> {
        let cells = table.get(index.wrapping_mul(N)..)?.first_chunk::<N>()?;
        Some(cells.each_ref().map(|cell| cell.load(Ordering::Relaxed)))
    }

    pub(crate) fn set_route(&self, index: usize, route: &Route) {
        Self::write(&self.routes, index * Route::WORDS, route.words());
    }

    #[inline(always)]
    pub(crate) fn route(&self, index: usize) -> Option<Route> {
        Self::read(&self.routes, index).map(Route::from_words)
    }

    fn set_wave(&self, index: usize, wave: &Wave) {
        Self::write(&self.waves, index * WAVE_WORDS, wave.words());
    }

    #[inline(always)]
    fn wave(&self, index: usize) -> Option<Cells<'_>> {
        let cells = self.waves.get(index * WAVE_WORDS..)?;
        cells.first_chunk().map(Cells)
    }

    /// Whether the modulator runs at audio rate.
    #[inline(always)]
    fn is_fast(&self, index: usize) -> bool {
        let flags = self.waves.get(index * WAVE_WORDS + 2);
        flags.is_some_and(|flags| {
            flags.load(Ordering::Relaxed) & KLANG_MODULATOR_FLAG_AUDIO_RATE != 0
        })
    }

    /// Point `x` of the curve, counted from 0, with a straight line between the points.
    #[inline(always)]
    fn curve(&self, curve: u32, x: f32) -> f32 {
        let x = limit(x, 0.0, (POINTS - 1) as f32);
        let index = (x as usize).min(POINTS - 2);
        let first = curve as usize * POINTS + index;
        let Some([a, b]) = self
            .curves
            .get(first..)
            .and_then(|cells| cells.first_chunk::<2>())
            .map(|cells| {
                cells
                    .each_ref()
                    .map(|cell| f32::from_bits(cell.load(Ordering::Relaxed)))
            })
        else {
            return 0.0;
        };
        a + (b - a) * (x - index as f32)
    }

    /// What `route` adds to its target for this value of its source.
    #[inline(always)]
    fn follow(&self, route: &Route, source: f32) -> f32 {
        let y = if route.curve() == LINEAR {
            source
        } else {
            self.curve(route.curve(), (source - route.start) * route.slope)
        };
        route.scale * y + route.offset
    }
}

// ---- Audio thread -------------------------------------------------------------------------------

/// Control to audio. Instances announce themselves here before their voices arrive.
#[derive(Clone, Copy, Debug)]
pub enum Message {
    Begin(Begin),
    /// Own RTPC values of an instance: the first `count` pairs.
    Set {
        instance: KlangInstanceId,
        count: u8,
        rtpcs: [u8; OWN_RTPCS],
        values: [f32; OWN_RTPCS],
    },
    /// Definition of an RTPC.
    Rtpc {
        index: u8,
        desc: KlangRtpcDesc,
    },
}

/// An instance that the rules have let through.
#[derive(Clone, Copy, Debug)]
pub struct Begin {
    pub instance: KlangInstanceId,
    pub user_data: u64,
    pub seed: u32,
    pub hdr_db: f32,
    /// Its routes in the shared table.
    pub first_route: u16,
    pub routes: u8,
}

/// What the routes of an instance make of one voice in this quantum. Sums, except `weight`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceMod {
    pub gain_db: f32,
    /// Semitones.
    pub pitch: f32,
    /// Octaves.
    pub lowpass: f32,
    pub highpass: f32,
    pub pan: f32,
    pub width: f32,
    /// Reverb and delay, dB.
    pub sends: [f32; 2],
    /// Degrees.
    pub spread: f32,
    /// Level of the event plus its routes.
    pub hdr_db: f32,
    pub weight: f32,
    /// [`Modulation::shape`] has work to do.
    pub audio_rate: bool,
}

impl VoiceMod {
    pub const NEUTRAL: Self = Self {
        gain_db: 0.0,
        pitch: 0.0,
        lowpass: 0.0,
        highpass: 0.0,
        pan: 0.0,
        width: 0.0,
        sends: [0.0; 2],
        spread: 0.0,
        hdr_db: 0.0,
        weight: 1.0,
        audio_rate: false,
    };

    /// The sums of all routes, one per target, limited to what section 5.7 allows.
    #[inline(always)]
    fn from_sums(sums: &[f32; 16], hdr_db: f32) -> Self {
        let mut x = *sums;
        for (x, (low, high)) in x.iter_mut().zip(&LIMITS) {
            *x = within(*x, *low, *high);
        }
        let [
            _,
            gain_db,
            pitch,
            lowpass,
            highpass,
            pan,
            width,
            reverb,
            delay,
            spread,
            hdr,
            weight,
            ..,
        ] = x;
        Self {
            gain_db,
            pitch,
            lowpass,
            highpass,
            pan,
            width,
            sends: [reverb, delay],
            spread,
            hdr_db: hdr_db + hdr,
            weight,
            audio_rate: false,
        }
    }
}

/// Range of the sum for each `KLANG_MOD_*`. Filters, pan and width meet their own limits in the lane.
const LIMITS: [(f32, f32); 16] = {
    let level = (-144.0, 24.0);
    let octaves = (-16.0, 16.0);
    let mut limits = [(0.0, 0.0); 16];
    limits[KLANG_MOD_GAIN_DB as usize] = level;
    limits[KLANG_MOD_PITCH_SEMITONES as usize] = PITCH;
    limits[KLANG_MOD_LOWPASS_OCTAVES as usize] = octaves;
    limits[KLANG_MOD_HIGHPASS_OCTAVES as usize] = octaves;
    limits[KLANG_MOD_PAN as usize] = (-2.0, 2.0);
    limits[KLANG_MOD_WIDTH as usize] = (-2.0, 2.0);
    limits[KLANG_MOD_REVERB_SEND_DB as usize] = level;
    limits[KLANG_MOD_DELAY_SEND_DB as usize] = level;
    limits[KLANG_MOD_SPREAD_DEG as usize] = (-360.0, 360.0);
    limits[KLANG_MOD_HDR_LEVEL_DB as usize] = level;
    limits[KLANG_MOD_WEIGHT as usize] = (0.0, 1.0);
    limits
};
/// Semitones for a ratio of 0.125 to 8.
const PITCH: (f32, f32) = (-36.0, 36.0);

fn semitones(sums: &[f32; 16]) -> f32 {
    let (low, high) = PITCH;
    within(at(sums, KLANG_MOD_PITCH_SEMITONES as usize), low, high)
}

/// Limits a sum. One that got lost in an overflow has no effect.
#[inline(always)]
fn within(x: f32, low: f32, high: f32) -> f32 {
    if x.is_nan() { 0.0 } else { limit(x, low, high) }
}

/// What a voice knows about itself, for the built-in sources.
#[derive(Clone, Copy, Debug)]
pub struct Heard<'a> {
    pub placement: Option<&'a Placement>,
    /// Frames since its start.
    pub age: u64,
    /// This is its first quantum.
    pub starts: bool,
    /// It has a lane. A virtual voice needs only its pitch in every quantum.
    pub real: bool,
    /// Its fade-out has begun.
    pub stopping: bool,
}

/// An RTPC on the audio thread. Speeds are per frame, 0 jumps.
#[derive(Clone, Copy, Debug, Default)]
struct Rtpc {
    min: f32,
    max: f32,
    default: f32,
    up: f32,
    down: f32,
    /// Value of the engine, at the end of this quantum.
    value: f32,
    defined: bool,
    /// Every instance has a value of its own.
    own: bool,
}

impl Rtpc {
    /// `value` on its way to `goal`, `frames` later.
    #[inline]
    fn seek(&self, value: f32, goal: f32, frames: f32) -> f32 {
        let change = goal - value;
        let speed = if change > 0.0 { self.up } else { self.down };
        if speed <= 0.0 {
            return goal;
        }
        let step = speed * frames;
        if change.abs() <= step {
            goal
        } else {
            value + step.copysign(change)
        }
    }
}

/// A playing event. Its record outlives it until the place is needed again. What every quantum reads
/// comes first and lies close together, because the voices rendered in between empty the cache.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
struct Instance {
    id: KlangInstanceId,
    /// First quantum of its first voice.
    start: u64,
    /// The clock its RTPC values and its modulators are for.
    moved: u64,
    waved: u64,
    seed: u32,
    hdr_db: f32,
    /// Bit per route to the pitch.
    pitch: u32,
    first_route: u16,
    routes: u8,
    rtpcs: u8,
    waves: u8,
    /// Bit per modulator whose value is there for `waved`.
    known: u8,
    begun: bool,
    seeking: bool,
    wave_ids: [u8; OWN_MODULATORS],
    /// Where the source of each route is: index into `values` or `outputs`.
    places: [u8; OWN_ROUTES],
    outputs: [f32; OWN_MODULATORS],
    values: [f32; OWN_RTPCS],
    goals: [f32; OWN_RTPCS],
    rtpc_ids: [u8; OWN_RTPCS],
    user_data: u64,
}

impl Instance {
    const NONE: Self = Self {
        id: 0,
        user_data: 0,
        start: 0,
        moved: 0,
        waved: NEVER,
        seed: 0,
        hdr_db: 0.0,
        first_route: 0,
        routes: 0,
        rtpcs: 0,
        waves: 0,
        known: 0,
        begun: false,
        seeking: false,
        pitch: 0,
        places: [NOWHERE; OWN_ROUTES],
        rtpc_ids: [0; OWN_RTPCS],
        values: [0.0; OWN_RTPCS],
        goals: [0.0; OWN_RTPCS],
        wave_ids: [0; OWN_MODULATORS],
        outputs: [0.0; OWN_MODULATORS],
    };

    /// Finds the entry of `id` in a list, or adds it. [`NOWHERE`] if the list is full.
    fn place(ids: &mut [u8], count: &mut u8, id: u8) -> (u8, bool) {
        let used = usize::from(*count);
        if let Some(place) = ids.iter().take(used).position(|other| *other == id) {
            return (place as u8, false);
        }
        let Some(entry) = ids.get_mut(used) else {
            return (NOWHERE, false);
        };
        *entry = id;
        *count += 1;
        (used as u8, true)
    }

    fn new(from: &Begin, now: u64, shared: &Shared, rtpcs: &[Rtpc; RTPCS]) -> Self {
        let mut new = Self {
            id: from.instance,
            user_data: from.user_data,
            start: now,
            moved: now,
            seed: from.seed,
            hdr_db: from.hdr_db,
            first_route: from.first_route,
            routes: from.routes.min(OWN_ROUTES as u8),
            ..Self::NONE
        };
        for index in 0..usize::from(new.routes) {
            let Some(route) = shared.route(usize::from(new.first_route) + index) else {
                continue;
            };
            if route.target() == KLANG_MOD_PITCH_SEMITONES {
                new.pitch |= 1u32.checked_shl(index as u32).unwrap_or(0);
            }
            let source = route.source();
            let place = match route.kind() {
                KLANG_MOD_SOURCE_RTPC => {
                    let Some(rtpc) = rtpcs.get(source).filter(|rtpc| rtpc.own) else {
                        continue;
                    };
                    let (place, added) =
                        Self::place(&mut new.rtpc_ids, &mut new.rtpcs, source as u8);
                    if added {
                        for list in [&mut new.values, &mut new.goals] {
                            if let Some(value) = list.get_mut(usize::from(place)) {
                                *value = rtpc.default;
                            }
                        }
                    }
                    place
                }
                KLANG_MOD_SOURCE_MODULATOR => {
                    Self::place(&mut new.wave_ids, &mut new.waves, source as u8).0
                }
                _ => continue,
            };
            if let Some(entry) = new.places.get_mut(index) {
                *entry = place;
            }
        }
        new
    }

    /// Brings its RTPC values to the clock `now`.
    #[inline]
    fn seek(&mut self, now: u64, rtpcs: &[Rtpc; RTPCS]) {
        let frames = now.saturating_sub(self.moved);
        self.moved = now;
        if !self.seeking || frames == 0 {
            return;
        }
        let mut seeking = false;
        let pairs = self.values.iter_mut().zip(&self.goals);
        for ((value, goal), id) in pairs.zip(&self.rtpc_ids).take(usize::from(self.rtpcs)) {
            if value != goal
                && let Some(rtpc) = rtpcs.get(usize::from(*id))
            {
                *value = rtpc.seek(*value, *goal, frames as f32);
                seeking |= value != goal;
            }
        }
        self.seeking = seeking;
    }

    fn set(&mut self, id: u8, value: f32, rtpcs: &[Rtpc; RTPCS]) {
        let used = usize::from(self.rtpcs);
        let Some(place) = self.rtpc_ids.iter().take(used).position(|x| *x == id) else {
            return;
        };
        let value = rtpcs
            .get(usize::from(id))
            .map_or(value, |rtpc| limit(value, rtpc.min, rtpc.max));
        if let Some(goal) = self.goals.get_mut(place) {
            *goal = value;
        }
        // The first value is where it starts, not where it goes.
        if self.begun {
            self.seeking = true;
        } else if let Some(entry) = self.values.get_mut(place) {
            *entry = value;
        }
    }

    /// Output of modulator `place` at `now`. A voice that fades out while its instance plays on has
    /// a release of its own.
    #[inline]
    fn wave(&mut self, place: u8, now: u64, released: u64, shared: &Shared, second: f64) -> f32 {
        if self.waved != now {
            (self.waved, self.known) = (now, 0);
        }
        let bit = 1u8.checked_shl(u32::from(place)).unwrap_or(0);
        let index = usize::from(place);
        if self.known & bit != 0 && released == NEVER {
            return at(&self.outputs, index);
        }
        let Some(wave) = shared.wave(usize::from(at(&self.wave_ids, index))) else {
            return 0.0;
        };
        let value = wave.at(now, self.start, released, self.seed, second);
        if released == NEVER
            && let Some(entry) = self.outputs.get_mut(index)
        {
            *entry = value;
            self.known |= bit;
        }
        value
    }
}

/// What belongs to a voice slot.
#[derive(Clone, Copy, Debug)]
struct Slot {
    member: u64,
    made: VoiceMod,
    /// The voice has rendered a quantum.
    ran: bool,
    /// It is in [`Modulation::running`].
    listed: bool,
    /// Its last evaluation saw it with a lane.
    real: bool,
    /// Some route wants to know where it is, which only the voice itself can tell.
    placed: bool,
    /// Start of its fade-out.
    released: u64,
    /// Last quantum in which the voice asked for its values.
    asked: u64,
    /// Quantum of the last evaluation, and the age of the voice in it.
    seen: u64,
    age: u64,
    /// Routes that run at audio rate, a bit each.
    fast: u32,
    /// Metres per second.
    speed: f32,
}

impl Slot {
    const NONE: Self = Self {
        member: 0,
        made: VoiceMod::NEUTRAL,
        ran: false,
        listed: false,
        real: false,
        placed: false,
        released: NEVER,
        asked: NEVER,
        seen: NEVER,
        age: 0,
        fast: 0,
        speed: 0.0,
    };
}

/// What all evaluations of a quantum have in common.
#[derive(Clone, Copy)]
struct Scene<'a> {
    interval: u64,
    shared: &'a Shared,
    rtpcs: &'a [Rtpc; RTPCS],
    now: u64,
    end: u64,
    second: f64,
}

impl Scene<'_> {
    /// Runs the routes of an instance for one of its voices.
    #[inline]
    fn run(&self, slot: &mut Slot, instance: &mut Instance, heard: &Heard<'_>, fresh: bool) {
        // An edge, realization or release always evaluates immediately. Pitch
        // stays sample-clock accurate and the audio-rate carriers keep running.
        let edge = fresh
            || heard.starts
            || heard.real != slot.real
            || heard.stopping != (slot.released != NEVER);
        (slot.seen, slot.age, slot.real) = (self.now, heard.age, heard.real);
        slot.ran |= heard.age > 0;
        if heard.stopping && slot.released == NEVER {
            slot.released = self.now;
        }
        instance.seek(self.end, self.rtpcs);

        let every = edge
            || self
                .now
                .is_multiple_of(if heard.real { self.interval } else { TICK });
        let mut left = if every {
            u32::MAX >> (32 - u32::from(instance.routes)).min(31)
        } else {
            instance.pitch
        };
        if instance.routes == 0 {
            left = 0;
        }
        let layer = 1u32.checked_shl(split(slot.member).1).unwrap_or(0);
        let mut sums = [0f32; 16];
        sums[KLANG_MOD_WEIGHT as usize] = 1.0;
        let mut fast = 0;
        while left != 0 {
            let index = left.trailing_zeros() as usize;
            let bit = left & left.wrapping_neg();
            left &= left - 1;
            let Some(route) = self.shared.route(usize::from(instance.first_route) + index) else {
                break;
            };
            if route.layers & layer == 0 {
                continue;
            }
            let target = route.target();
            let source = match route.kind() {
                KLANG_MOD_SOURCE_CONSTANT => 1.0,
                KLANG_MOD_SOURCE_RTPC => match at(&instance.places, index) {
                    NOWHERE => at(self.rtpcs, route.source()).value,
                    place => at(&instance.values, usize::from(place)),
                },
                KLANG_MOD_SOURCE_MODULATOR => {
                    let place = at(&instance.places, index);
                    if target == KLANG_MOD_GAIN_DB && self.shared.is_fast(route.source()) {
                        fast |= bit;
                        continue;
                    }
                    instance.wave(place, self.end, slot.released, self.shared, self.second)
                }
                _ => {
                    let which = route.source() as u32;
                    slot.placed |= which != KLANG_BUILTIN_AGE_S;
                    builtin(which, heard, slot.speed, self.second)
                }
            };
            let value = self.shared.follow(&route, source);
            if let Some(sum) = sums.get_mut(target as usize) {
                if target == KLANG_MOD_WEIGHT {
                    *sum *= value;
                } else {
                    *sum += value;
                }
            }
        }
        if every {
            slot.fast = fast;
            let mut made = VoiceMod::from_sums(&sums, instance.hdr_db);
            made.audio_rate = fast != 0;
            if heard.real && slot.ran {
                let near = |x: f32, was: f32| limit(x, was - CORNER_STEP, was + CORNER_STEP);
                made.lowpass = near(made.lowpass, slot.made.lowpass);
                made.highpass = near(made.highpass, slot.made.highpass);
            }
            slot.made = made;
        } else {
            slot.made.pitch = semitones(&sums);
        }
    }
}

/// Audio-rate gain of one voice. A copy, because its tail may need it after slot and instance have
/// gone to others.
#[derive(Clone, Copy, Debug)]
struct Carrier {
    voice: KlangVoiceId,
    start: u64,
    routes: u32,
    first_route: u16,
}

impl Carrier {
    const NONE: Self = Self {
        voice: 0,
        start: 0,
        routes: 0,
        first_route: 0,
    };
}

/// Modulation on the audio thread. There is one from the first definition on.
#[derive(Debug)]
pub struct Modulation {
    pub(crate) interval: u64,
    shared: Arc<Shared>,
    /// Length of a frame in seconds.
    second: f64,
    now: u64,
    /// End of the quantum, which all values are for.
    end: u64,
    rtpcs: Box<[Rtpc; RTPCS]>,
    /// RTPCs of the engine: the first `count` entries.
    global: Box<[u8; RTPCS]>,
    count: usize,
    instances: Box<[Instance]>,
    slots: Box<[Slot]>,
    /// Slots whose voices were evaluated in the last quantum: the first `runners` entries.
    running: Box<[u16]>,
    runners: usize,
    /// The voice in each slot and the one before.
    carriers: Box<[[Carrier; 2]]>,
}

impl Part for Modulation {}

impl Modulation {
    fn new(shared: Arc<Shared>, sample_rate: u32, slots: usize) -> Self {
        Self {
            shared,
            interval: QUANTUM as u64,
            second: 1.0 / f64::from(sample_rate.max(1)),
            now: 0,
            end: 0,
            rtpcs: Box::new([Rtpc::default(); RTPCS]),
            global: Box::new([0; RTPCS]),
            count: 0,
            instances: vec![Instance::NONE; INSTANCES].into_boxed_slice(),
            slots: vec![Slot::NONE; slots].into_boxed_slice(),
            running: vec![0; slots].into_boxed_slice(),
            runners: 0,
            carriers: vec![[Carrier::NONE; 2]; slots].into_boxed_slice(),
        }
    }

    const fn heap_bytes(slots: usize) -> usize {
        size_of::<Self>()
            + size_of::<[Rtpc; RTPCS]>()
            + RTPCS
            + INSTANCES * size_of::<Instance>()
            + slots * (size_of::<Slot>() + size_of::<u16>() + size_of::<[Carrier; 2]>())
    }

    pub fn apply(&mut self, message: &Message, now: u64, params: &mut Params) {
        // Voices of the same block are set up before the next `tick`.
        self.end = now;
        match message {
            Message::Begin(begin) => {
                if let Some(entry) = self.instances.get_mut(index_of(begin.instance)) {
                    *entry = Instance::new(begin, now, &self.shared, &self.rtpcs);
                }
            }
            Message::Set {
                instance,
                count,
                rtpcs,
                values,
            } => {
                let entry = self.instances.get_mut(index_of(*instance));
                if let Some(entry) = entry.filter(|entry| entry.id == *instance) {
                    entry.seek(now, &self.rtpcs);
                    for (id, value) in rtpcs.iter().zip(values).take(usize::from(*count)) {
                        entry.set(*id, *value, &self.rtpcs);
                    }
                }
            }
            Message::Rtpc { index, desc } => self.define(*index, desc, params),
        }
    }

    fn define(&mut self, id: u8, desc: &KlangRtpcDesc, params: &mut Params) {
        let index = usize::from(id);
        let Some(rtpc) = self.rtpcs.get_mut(index) else {
            return;
        };
        let was = rtpc.defined && !rtpc.own;
        let own = desc.flags & KLANG_RTPC_FLAG_INSTANCE != 0;
        *rtpc = Rtpc {
            min: desc.min_value,
            max: desc.max_value,
            default: desc.default_value,
            up: (f64::from(desc.seek_up_per_s) * self.second) as f32,
            down: (f64::from(desc.seek_down_per_s) * self.second) as f32,
            value: rtpc.value,
            defined: true,
            own,
        };
        let target = Target::Rtpc { index };
        if own {
            if was && let Some(place) = self.global.iter().take(self.count).position(|x| *x == id) {
                self.count -= 1;
                let last = at(&*self.global, self.count);
                if let Some(entry) = self.global.get_mut(place) {
                    *entry = last;
                }
            }
        } else if was {
            // The game may have moved it already. It only has to fit the new range.
            rtpc.value = limit(rtpc.value, rtpc.min, rtpc.max);
            let goal = limit(params.get(target), rtpc.min, rtpc.max);
            if goal != params.get(target) {
                params.jump(target, goal);
            }
        } else {
            rtpc.value = rtpc.default;
            params.jump(target, rtpc.default);
            if let Some(entry) = self.global.get_mut(self.count) {
                *entry = id;
                self.count += 1;
            }
        }
    }

    /// Moves the RTPCs of the engine to the end of the quantum that starts at `now`, and runs the
    /// routes of all voices that will most likely want them. One after the other they take half the
    /// time they need between the lanes, where nothing is in the cache.
    pub fn tick(&mut self, now: u64, params: &Params) {
        let before = self.now;
        (self.now, self.end) = (now, now + QUANTUM as u64);
        for index in self.global.iter().take(self.count) {
            let index = usize::from(*index);
            if let Some(rtpc) = self.rtpcs.get_mut(index) {
                let goal = params.get(Target::Rtpc { index });
                let goal = limit(goal, rtpc.min, rtpc.max);
                rtpc.value = rtpc.seek(rtpc.value, goal, QUANTUM as f32);
            }
        }

        let scene = Scene {
            interval: self.interval,
            shared: &self.shared,
            rtpcs: &self.rtpcs,
            now: self.now,
            end: self.end,
            second: self.second,
        };
        let mut index = 0;
        while index < self.runners {
            let slot = self.slots.get_mut(usize::from(at(&self.running, index)));
            let Some(slot) = slot.filter(|slot| slot.asked == before) else {
                // It has ended, or it waits. Its next evaluation brings it back.
                self.runners -= 1;
                let last = at(&self.running, self.runners);
                if let Some(entry) = self.running.get_mut(index) {
                    let gone = core::mem::replace(entry, last);
                    if let Some(slot) = self.slots.get_mut(usize::from(gone)) {
                        slot.listed = false;
                    }
                }
                continue;
            };
            index += 1;
            if !slot.ran || slot.placed {
                continue;
            }
            let id = split(slot.member).0;
            let instance = self.instances.get_mut(index_of(id));
            if let Some(instance) = instance.filter(|instance| instance.id == id) {
                let heard = Heard {
                    placement: None,
                    age: slot.age + QUANTUM as u64,
                    starts: false,
                    real: slot.real,
                    stopping: slot.released != NEVER,
                };
                scene.run(slot, instance, &heard, false);
            }
        }
    }

    /// `KlangInstanceDesc.user_data` of the instance behind `member`, the `user_data` that
    /// `KLANG_INSTANCE_VOICE` has built. Called once, when the voice starts.
    pub fn user_data(&self, member: u64) -> Option<u64> {
        let (id, _) = split(member);
        let instance = self.instances.get(index_of(id))?;
        (instance.id == id).then_some(instance.user_data)
    }

    /// New position and velocity of the voice in `slot`. Called at control rate.
    pub fn moved(&mut self, slot: usize, spatial: &KlangSpatialParams) {
        if let Some(slot) = self.slots.get_mut(slot) {
            let [x, y, z] = spatial.velocity;
            slot.speed = (x * x + y * y + z * z).sqrt();
        }
    }

    /// Runs the routes of one voice. Called by `pool.rs` when the voice is set up, and from then on
    /// once per quantum, before [`Self::of`].
    pub fn evaluate(&mut self, slot: usize, member: u64, heard: &Heard<'_>) {
        let index = slot;
        let Some(slot) = self.slots.get_mut(slot) else {
            return;
        };
        slot.asked = self.now;
        if slot.member == member
            && slot.seen == self.now
            && slot.ran
            && slot.age == heard.age
            && slot.real == heard.real
            && (slot.released != NEVER) == heard.stopping
        {
            // `tick` has seen it coming.
            return;
        }
        let id = split(member).0;
        let fresh = slot.member != member || slot.ran && heard.age == 0;
        if fresh {
            *slot = Slot {
                member,
                speed: slot.speed,
                listed: slot.listed,
                asked: slot.asked,
                ..Slot::NONE
            };
        }
        let instance = self.instances.get_mut(index_of(id));
        let Some(instance) = instance.filter(|instance| instance.id == id) else {
            return;
        };
        if !instance.begun {
            if fresh {
                // Its clock stands still until something of it plays.
                instance.start = self.end;
            } else {
                (instance.begun, instance.start) = (true, self.now);
            }
        }
        if !slot.listed
            && let Some(entry) = self.running.get_mut(self.runners)
        {
            *entry = index as u16;
            slot.listed = true;
            self.runners += 1;
        }
        let scene = Scene {
            interval: self.interval,
            shared: &self.shared,
            rtpcs: &self.rtpcs,
            now: self.now,
            end: self.end,
            second: self.second,
        };
        scene.run(slot, instance, heard, fresh);
    }

    /// Result of the last [`Self::evaluate`] for `slot`.
    #[inline]
    pub fn of(&self, slot: usize) -> VoiceMod {
        self.slots
            .get(slot)
            .map_or(VoiceMod::NEUTRAL, |slot| slot.made)
    }

    /// Audio-rate gain of a voice, for `KLANG_MODULATOR_FLAG_AUDIO_RATE`. Its tail may call this after
    /// its slot has gone to another voice. Called by `lane.rs`.
    pub fn shape(&mut self, voice: KlangVoiceId, now: u64, audio: &mut [Block]) {
        let index = slot_of(voice);
        let Some(carriers) = self.carriers.get_mut(index) else {
            return;
        };
        let known = carriers.iter().find(|carrier| carrier.voice == voice);
        let carrier = match known.copied() {
            Some(carrier) => carrier,
            None => {
                let [a, b] = carriers;
                let age = |carrier: &Carrier| {
                    generation_of(voice).wrapping_sub(generation_of(carrier.voice)) as i32
                };
                // A tail that two later voices have pushed out has only a moment left.
                if age(a) <= 0 || age(b) <= 0 {
                    return;
                }
                let old = if age(a) > age(b) { a } else { b };
                let Some(slot) = self.slots.get(index) else {
                    return;
                };
                let Some(instance) = self.instances.get(index_of(split(slot.member).0)) else {
                    return;
                };
                *old = Carrier {
                    voice,
                    start: instance.start,
                    routes: slot.fast,
                    first_route: instance.first_route,
                };
                *old
            }
        };
        let mut level = [0f32; QUANTUM];
        let mut left = carrier.routes;
        while left != 0 {
            let route = usize::from(carrier.first_route) + left.trailing_zeros() as usize;
            left &= left - 1;
            let Some(route) = self.shared.route(route) else {
                break;
            };
            let Some(wave) = self.shared.wave(route.source()) else {
                break;
            };
            let [_, shape, _, _, rate, depth, ..] = wave.0;
            let (shape, depth) = (word(shape), real(depth));
            let turn = f64::from(real(rate)) * self.second;
            let mut phase = wave.cycles(now, carrier.start, self.second);
            phase -= phase.floor();
            let age = now.saturating_sub(carrier.start) as f32;
            for (frame, level) in level.iter_mut().enumerate() {
                let begins = wave.begins(age + frame as f32);
                let m = depth * begins * oscillate(shape, phase as f32);
                *level += self.shared.follow(&route, m);
                phase += turn;
                if phase >= 1.0 {
                    phase -= 1.0;
                }
            }
        }
        let gain = level.map(|db| (within(db, -144.0, 24.0) * DB_TO_OCTAVES).exp2());
        for channel in audio {
            for (x, gain) in channel.iter_mut().zip(&gain) {
                *x *= gain;
            }
        }
    }
}

/// log2(10) / 20
const DB_TO_OCTAVES: f32 = core::f32::consts::LOG2_10 / 20.0;

/// `KLANG_BUILTIN_*` of a voice. One without a place is right at the listener.
fn builtin(which: u32, heard: &Heard<'_>, speed: f32, second: f64) -> f32 {
    if which == KLANG_BUILTIN_AGE_S {
        return ((heard.age + QUANTUM as u64) as f64 * second) as f32;
    }
    let Some(placement) = heard.placement else {
        return 0.0;
    };
    let [right, up, forward] = placement.direction;
    match which {
        KLANG_BUILTIN_DISTANCE_M => placement.distance,
        KLANG_BUILTIN_AZIMUTH_DEG => right.atan2(forward).to_degrees(),
        KLANG_BUILTIN_ELEVATION_DEG => limit(up, -1.0, 1.0).asin().to_degrees(),
        KLANG_BUILTIN_SPEED_MPS => speed,
        KLANG_BUILTIN_OCCLUSION => placement.occlusion,
        _ => 0.0,
    }
}

// ---- Control thread -----------------------------------------------------------------------------

/// Control half: curves, RTPCs and modulators.
#[derive(Debug)]
pub struct Definitions {
    supply: Supply<Modulation>,
    /// There from the first definition on, and then the audio half has its seat.
    shared: Option<Arc<Shared>>,
    /// `struct_size` is 0 for an RTPC that is not defined.
    rtpcs: Box<[KlangRtpcDesc]>,
    slots: usize,
}

impl Definitions {
    pub(crate) fn new(supply: Supply<Modulation>) -> Self {
        Self {
            supply,
            shared: None,
            rtpcs: Box::default(),
            slots: 0,
        }
    }

    /// The tables, and a seat for the audio half. Allocates them the first time.
    pub(crate) fn open(&mut self, desk: &mut Desk<'_>) -> Outcome<&Shared> {
        if self.shared.is_none() {
            let shared = Arc::new(Shared::new());
            let slots = desk.config.max_virtual_voices as usize;
            let rate = desk.config.sample_rate;
            let block = Box::new(Modulation::new(Arc::clone(&shared), rate, slots));
            desk.install(&mut self.supply, Place::Modulation, block, [])?;
            self.rtpcs = vec![KlangRtpcDesc::default(); RTPCS].into_boxed_slice();
            self.slots = slots;
            self.shared = Some(shared);
        }
        self.shared().ok_or(KlangStatus::InvalidState)
    }

    pub(crate) fn shared(&self) -> Option<&Shared> {
        self.shared.as_deref()
    }

    /// `klang_curve_define`
    pub fn define_curve(&mut self, curve: u32, points: &[f32], desk: &mut Desk<'_>) -> Outcome {
        check(valid::curve_id(curve) && valid::curve_points(points))?;
        let shared = self.open(desk)?;
        let points = points.iter().map(|point| point.to_bits());
        Shared::write(&shared.curves, curve as usize * POINTS, points);
        Ok(())
    }

    /// `klang_rtpc_define`
    pub fn define_rtpc(&mut self, rtpc: u32, desc: &KlangRtpcDesc, desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangRtpcDesc>(desc.struct_size)?;
        check(valid::rtpc_id(rtpc) && valid::rtpc(desc))?;
        self.open(desk)?;
        desk.post([Extra::Modulation(Message::Rtpc {
            index: rtpc as u8,
            desc: *desc,
        })])?;
        self.rtpcs[rtpc as usize] = *desc;
        Ok(())
    }

    /// `klang_modulator_define`
    pub fn define_modulator(
        &mut self,
        modulator: u32,
        desc: &KlangModulatorDesc,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        valid::size_of_struct::<KlangModulatorDesc>(desc.struct_size)?;
        check(valid::modulator_id(modulator) && valid::modulator(desc))?;
        let wave = Wave::new(desc, modulator, desk.config.sample_rate as f32);
        self.open(desk)?.set_wave(modulator as usize, &wave);
        Ok(())
    }

    /// Range of an RTPC of the engine.
    pub(crate) fn global_range(&self, rtpc: usize) -> Option<(f32, f32)> {
        let desc = self.rtpcs.get(rtpc)?;
        (desc.struct_size != 0 && desc.flags & KLANG_RTPC_FLAG_INSTANCE == 0)
            .then_some((desc.min_value, desc.max_value))
    }

    /// Whether every instance has its own value of this RTPC.
    pub(crate) fn is_own(&self, rtpc: usize) -> bool {
        self.rtpcs
            .get(rtpc)
            .is_some_and(|desc| desc.flags & KLANG_RTPC_FLAG_INSTANCE != 0)
    }

    pub fn heap_bytes(&self) -> usize {
        if self.shared.is_none() {
            return 0;
        }
        Shared::HEAP_BYTES + Modulation::heap_bytes(self.slots) + size_of_val(&*self.rtpcs)
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults;

    const SECOND: f64 = 1.0 / 48_000.0;

    fn wave(kind: u32, edit: impl FnOnce(&mut KlangModulatorDesc)) -> Wave {
        let mut desc = defaults::modulator(kind).unwrap();
        edit(&mut desc);
        assert!(valid::modulator(&desc));
        Wave::new(&desc, 7, 48_000.0)
    }

    impl Wave {
        fn at(&self, now: u64, start: u64, released: u64, seed: u32, second: f64) -> f32 {
            let cells = self.words().map(AtomicU32::new);
            Cells(&cells).at(now, start, released, seed, second)
        }
    }

    fn close(a: f32, b: f64, near: f64) {
        assert!((f64::from(a) - b).abs() < near, "{a} {b}");
    }

    fn route(source: u32, target: u32) -> KlangModRoute {
        KlangModRoute {
            source,
            target,
            layer_mask: 1,
            curve: KLANG_CURVE_LINEAR,
            scale: 1.0,
            ..Default::default()
        }
    }

    const fn source(kind: u32, index: u32) -> u32 {
        kind << 24 | index
    }

    #[test]
    fn oscillators_have_the_shapes_of_the_table() {
        let frac = |x: f64| x - x.floor();
        for shape in KLANG_LFO_SINE..=KLANG_LFO_SAW {
            let wave = wave(KLANG_MODULATOR_LFO, |desc| {
                desc.waveform = shape;
                desc.rate_hz = 3.7;
                desc.phase = 0.4;
                desc.depth = 2.0;
                desc.pulse_width = 0.3;
            });
            for now in (1_000..200_000).step_by(997) {
                let phase =
                    frac(f64::from(0.4f32) + f64::from(3.7f32) * (now - 1_000) as f64 * SECOND);
                let expected = match shape {
                    KLANG_LFO_SINE => (phase * core::f64::consts::TAU).sin(),
                    KLANG_LFO_TRIANGLE => 4.0 * (frac(phase - 0.25) - 0.5).abs() - 1.0,
                    KLANG_LFO_SQUARE => f64::from(phase < f64::from(0.3f32)) * 2.0 - 1.0,
                    _ => 2.0 * phase - 1.0,
                };
                close(wave.at(now, 1_000, NEVER, 1, SECOND), 2.0 * expected, 1e-5);
            }
        }
    }

    #[test]
    fn random_values_are_the_same_for_the_same_seed() {
        // Reference output of splitmix64 for the state 0.
        assert_eq!(splitmix64(0), 0xE220_A839_7B1D_CDAF);
        let hold = wave(KLANG_MODULATOR_LFO, |desc| {
            (desc.waveform, desc.rate_hz) = (KLANG_LFO_SAMPLE_HOLD, 10.0);
        });
        let at = |wave: &Wave, now, seed| wave.at(now, 0, NEVER, seed, SECOND);
        // 4,800 frames per step.
        assert_eq!(at(&hold, 100, 5), at(&hold, 4_700, 5));
        assert_ne!(at(&hold, 100, 5), at(&hold, 4_900, 5));
        assert_ne!(at(&hold, 100, 5), at(&hold, 100, 6));
        let smooth = wave(KLANG_MODULATOR_LFO, |desc| {
            (desc.waveform, desc.rate_hz) = (KLANG_LFO_SMOOTH_RANDOM, 10.0);
        });
        for step in 0..50 {
            let edge = step * 4_800;
            assert_eq!(at(&smooth, edge, 9), at(&hold, edge, 9));
            let half = 0.5 * (at(&hold, edge, 9) + at(&hold, edge + 4_800, 9));
            close(at(&smooth, edge + 2_400, 9), f64::from(half), 1e-5);
        }
        let offset = wave(KLANG_MODULATOR_RANDOM, |_| {});
        assert_eq!(at(&offset, 0, 3), at(&offset, 1 << 40, 3));
        let spread: Vec<f32> = (0..10_000).map(|seed| at(&offset, 0, seed)).collect();
        assert!(spread.iter().all(|x| (-1.0..1.0).contains(x)));
        assert!(spread.iter().sum::<f32>().abs() < 200.0);
        // One that follows the clock is the same in every instance.
        let free = wave(KLANG_MODULATOR_LFO, |desc| {
            desc.waveform = KLANG_LFO_SAMPLE_HOLD;
            desc.flags = KLANG_MODULATOR_FLAG_FREE_RUN;
        });
        assert_eq!(
            free.at(90_000, 0, NEVER, 1, SECOND),
            free.at(90_000, 80_000, NEVER, 2, SECOND)
        );
    }

    #[test]
    fn envelopes_run_through_their_segments() {
        let wave = wave(KLANG_MODULATOR_ENVELOPE, |desc| {
            desc.delay_ms = 10.0;
            desc.attack_ms = 20.0;
            desc.hold_ms = 30.0;
            desc.decay_ms = 40.0;
            desc.sustain = 0.25;
            desc.release_ms = 50.0;
            desc.depth = 4.0;
        });
        let at = |ms: u64, released: u64| wave.at(ms * 48, 0, released, 1, SECOND);
        for (ms, value) in [
            (0, 0.0),
            (10, 0.0),
            (20, 0.5),
            (30, 1.0),
            (60, 1.0),
            (80, 0.625),
            (100, 0.25),
            (9_000, 0.25),
        ] {
            close(at(ms, NEVER), 4.0 * value, 1e-5);
        }
        // Released at the peak, and in the middle of the attack.
        close(at(65, 40 * 48), 2.0, 1e-5);
        close(at(90, 40 * 48), 0.0, 1e-9);
        close(at(45, 20 * 48), 1.0, 1e-5);
        // Without times it is a gate.
        let gate = Wave::new(
            &defaults::modulator(KLANG_MODULATOR_ENVELOPE).unwrap(),
            0,
            48_000.0,
        );
        assert_eq!(gate.at(0, 0, NEVER, 1, SECOND), 1.0);
        assert_eq!(gate.at(10, 0, 10, 1, SECOND), 0.0);
    }

    #[test]
    fn routes_survive_the_table_and_curves_hold_their_ends() {
        let shared = Shared::new();
        let from = KlangModRoute {
            source: source(KLANG_MOD_SOURCE_RTPC, 255),
            target: KLANG_MOD_WEIGHT,
            layer_mask: 1 << 31,
            curve: 255,
            curve_min: 10.0,
            curve_max: -10.0,
            scale: 2.0,
            offset: 1.0,
        };
        let route = Route::new(&from);
        shared.set_route(ROUTES - 1, &route);
        assert_eq!(shared.route(ROUTES - 1), Some(route));
        assert_eq!(shared.route(ROUTES), None);
        assert_eq!((route.kind(), route.source()), (KLANG_MOD_SOURCE_RTPC, 255));
        assert_eq!((route.target(), route.curve()), (KLANG_MOD_WEIGHT, 255));
        // An undefined curve is a line from 0 to 1, here from right to left.
        for (x, y) in [
            (10.0, 1.0),
            (0.0, 2.0),
            (-10.0, 3.0),
            (99.0, 1.0),
            (-99.0, 3.0),
        ] {
            close(shared.follow(&route, x), y, 1e-6);
        }
        let line = Route::new(&KlangModRoute {
            curve: KLANG_CURVE_LINEAR,
            ..from
        });
        assert_eq!(shared.follow(&line, 50.0), 101.0);
    }

    struct Bench {
        modulation: Modulation,
        params: Params,
        now: u64,
    }

    impl Bench {
        const ID: u64 = 1 << 16 | 1;

        fn new(routes: &[KlangModRoute], waves: &[Wave]) -> Self {
            let shared = Shared::new();
            for (at, route) in routes.iter().enumerate() {
                assert!(valid::route(route));
                shared.set_route(at, &Route::new(route));
            }
            for (at, wave) in waves.iter().enumerate() {
                shared.set_wave(at, wave);
            }
            Self {
                modulation: Modulation::new(Arc::new(shared), 48_000, 8),
                params: Params::new(48_000.0),
                now: 0,
            }
        }

        fn send(&mut self, message: Message) {
            self.modulation.apply(&message, self.now, &mut self.params);
        }

        fn rtpc(&mut self, index: u8, flags: u32, up: f32, down: f32) {
            self.send(Message::Rtpc {
                index,
                desc: KlangRtpcDesc {
                    flags,
                    min_value: 0.0,
                    max_value: 100.0,
                    default_value: 10.0,
                    seek_up_per_s: up,
                    seek_down_per_s: down,
                    ..Default::default()
                },
            });
        }

        fn begin(&mut self, routes: u8) {
            self.send(Message::Begin(Begin {
                instance: Self::ID,
                user_data: 77,
                seed: 1,
                hdr_db: 3.0,
                first_route: 0,
                routes,
            }));
        }

        fn set(&mut self, id: u8, value: f32) {
            let (mut rtpcs, mut values) = ([0; OWN_RTPCS], [0.0; OWN_RTPCS]);
            (rtpcs[0], values[0]) = (id, value);
            self.send(Message::Set {
                instance: Self::ID,
                count: 1,
                rtpcs,
                values,
            });
        }

        fn heard(age: u64, real: bool, stopping: bool) -> Heard<'static> {
            Heard {
                placement: None,
                age,
                starts: age == 0,
                real,
                stopping,
            }
        }

        fn quantum(&mut self, age: u64, real: bool, stopping: bool) -> VoiceMod {
            self.params.advance(self.now + 64, |_| None);
            self.modulation.tick(self.now, &self.params);
            let heard = Self::heard(age, real, stopping);
            self.modulation.evaluate(2, Self::ID, &heard);
            self.now += 64;
            self.modulation.of(2)
        }
    }

    #[test]
    fn values_of_an_instance_start_where_they_are_set_and_then_seek() {
        let rtpc = source(KLANG_MOD_SOURCE_RTPC, 4);
        let mut bench = Bench::new(
            &[
                route(rtpc, KLANG_MOD_PAN),
                route(rtpc, KLANG_MOD_SPREAD_DEG),
            ],
            &[],
        );
        // 750 and 1,500 units per second are 1 and 2 per quantum.
        bench.rtpc(4, KLANG_RTPC_FLAG_INSTANCE, 750.0, 1_500.0);
        bench.begin(2);
        assert_eq!(bench.modulation.user_data(Bench::ID | 5 << 56), Some(77));
        assert_eq!(bench.modulation.user_data(Bench::ID + (1 << 16)), None);
        bench.set(4, 20.0);
        bench.set(9, 1.0);
        let play = Bench::heard(0, false, false);
        bench.modulation.evaluate(2, Bench::ID, &play);
        assert_eq!(bench.modulation.of(2).spread, 20.0);
        assert_eq!(bench.modulation.of(2).pan, 2.0, "limited");
        assert_eq!(bench.modulation.of(2).hdr_db, 3.0);
        assert_eq!(bench.quantum(0, true, false).spread, 20.0);
        bench.set(4, 25.0);
        for step in 1..=6 {
            let spread = bench.quantum(64 * step, true, false).spread;
            assert_eq!(spread, (20.0 + step as f32).min(25.0));
        }
        // Down twice as fast, and beyond the range only to its end.
        bench.set(4, -50.0);
        assert_eq!(bench.quantum(500, true, false).spread, 23.0);
        // A value that nobody asks for moves on all the same.
        for _ in 0..4 {
            bench.modulation.tick(bench.now, &bench.params);
            bench.now += 64;
        }
        assert_eq!(bench.quantum(800, true, false).spread, 13.0);
        assert_eq!(bench.quantum(6_400, true, false).spread, 11.0);
    }

    #[test]
    fn values_of_the_engine_follow_their_parameter() {
        let mut bench = Bench::new(
            &[route(
                source(KLANG_MOD_SOURCE_RTPC, 200),
                KLANG_MOD_SPREAD_DEG,
            )],
            &[],
        );
        bench.rtpc(200, 0, 750.0, 0.0);
        bench.begin(1);
        assert_eq!(bench.quantum(0, true, false).spread, 10.0);
        bench.params.set(Target::Rtpc { index: 200 }, 13.0, 0.0);
        for expected in [11.0, 12.0, 13.0, 13.0] {
            assert_eq!(bench.quantum(64, true, false).spread, expected);
        }
        // Down it jumps.
        bench.params.set(Target::Rtpc { index: 200 }, 2.0, 0.0);
        assert_eq!(bench.quantum(64, true, false).spread, 2.0);
        // A new definition keeps the value, and one for instances takes it away.
        bench.rtpc(200, 0, 0.0, 0.0);
        assert_eq!(bench.quantum(64, true, false).spread, 2.0);
        bench.rtpc(200, KLANG_RTPC_FLAG_INSTANCE, 0.0, 0.0);
        assert_eq!(bench.modulation.count, 0);
        bench.begin(1);
        assert_eq!(bench.quantum(0, true, false).spread, 10.0);
    }

    #[test]
    fn a_modulator_starts_with_the_first_voice_and_lets_go_with_it() {
        let envelope = wave(KLANG_MODULATOR_ENVELOPE, |desc| {
            (desc.attack_ms, desc.release_ms) = (100.0, 10.0);
        });
        let modulator = source(KLANG_MOD_SOURCE_MODULATOR, 0);
        let mut bench = Bench::new(&[route(modulator, KLANG_MOD_WEIGHT)], &[envelope]);
        bench.begin(1);
        // Set up now, heard only 100 quanta later.
        bench
            .modulation
            .evaluate(2, Bench::ID, &Bench::heard(0, false, false));
        assert_eq!(bench.modulation.of(2).weight, 0.0);
        for _ in 0..100 {
            bench.modulation.tick(bench.now, &bench.params);
            bench.now += 64;
        }
        close(bench.quantum(0, true, false).weight, 64.0 / 4_800.0, 1e-6);
        close(bench.quantum(64, true, false).weight, 128.0 / 4_800.0, 1e-6);
        // 10 ms are 480 frames, 7.5 quanta. It had come to 128 of 4,800.
        let peak = 128.0 / 4_800.0;
        close(
            bench.quantum(128, true, true).weight,
            peak * (1.0 - 64.0 / 480.0),
            1e-6,
        );
        close(
            bench.quantum(192, true, true).weight,
            peak * (1.0 - 128.0 / 480.0),
            1e-6,
        );
    }

    #[test]
    fn tiers_thin_only_control_routes_and_refresh_on_release() {
        let age = source(KLANG_MOD_SOURCE_BUILTIN, KLANG_BUILTIN_AGE_S);
        let routes = [
            route(age, KLANG_MOD_PITCH_SEMITONES),
            route(age, KLANG_MOD_LOWPASS_OCTAVES),
        ];
        for (tier, stride) in [
            (KlangCapabilityTier::Full, 1),
            (KlangCapabilityTier::HandheldLite, 2),
            (KlangCapabilityTier::UltraCompact, 4),
        ] {
            let mut bench = Bench::new(&routes, &[]);
            bench.modulation.interval = tier.modulation_interval();
            bench.begin(2);
            let mut last = 0.0;
            for step in 0..8 {
                let made = bench.quantum(step * 64, true, step >= 5);
                let seconds = ((step + 1) * 64) as f32 / 48_000.0;
                assert_eq!(made.pitch, seconds);
                if step % stride == 0 || step == 5 {
                    last = seconds;
                }
                assert_eq!(made.lowpass, last, "{tier:?} step {step}");
            }
        }
    }

    #[test]
    fn virtual_voices_refresh_only_their_pitch() {
        let age = source(KLANG_MOD_SOURCE_BUILTIN, KLANG_BUILTIN_AGE_S);
        let routes = [
            route(age, KLANG_MOD_PITCH_SEMITONES),
            route(age, KLANG_MOD_LOWPASS_OCTAVES),
            KlangModRoute {
                layer_mask: 2,
                ..route(age, KLANG_MOD_PITCH_SEMITONES)
            },
        ];
        let mut bench = Bench::new(&routes, &[]);
        bench.begin(3);
        let mut last = 0.0;
        for step in 0..64u64 {
            let made = bench.quantum(step * 64, false, false);
            let seconds = ((step + 1) * 64) as f32 / 48_000.0;
            assert_eq!(made.pitch, seconds);
            if step % 4 == 0 {
                last = seconds;
            }
            assert_eq!(made.lowpass, last);
        }
    }

    #[test]
    fn audio_rate_gain_is_exact_per_sample_and_outlives_the_voice() {
        let tremolo = wave(KLANG_MODULATOR_LFO, |desc| {
            (desc.rate_hz, desc.depth) = (150.0, 6.0);
            desc.flags = KLANG_MODULATOR_FLAG_AUDIO_RATE;
        });
        let modulator = source(KLANG_MOD_SOURCE_MODULATOR, 0);
        let routes = [
            route(modulator, KLANG_MOD_GAIN_DB),
            // Everything else gets the value of the edge.
            route(modulator, KLANG_MOD_SPREAD_DEG),
        ];
        let mut bench = Bench::new(&routes, &[tremolo]);
        bench.begin(2);
        bench
            .modulation
            .evaluate(2, Bench::ID, &Bench::heard(0, true, false));
        let voice = |generation: u64| generation << 32 | 3;
        let expected = |frame: u64| {
            let turns = 150.0 * frame as f64 * SECOND;
            10f64.powf(6.0 * (turns * core::f64::consts::TAU).sin() / 20.0)
        };
        for step in 0..40u64 {
            let made = bench.quantum(step * 64, true, false);
            assert!(made.audio_rate && made.gain_db == 0.0);
            let mut audio = [[1f32; 64]; 2];
            bench.modulation.shape(voice(1), step * 64, &mut audio);
            for (frame, x) in audio[1].iter().enumerate() {
                close(*x, expected(step * 64 + frame as u64), 2e-5);
            }
            close(made.spread, 20.0 * expected(step * 64 + 64).log10(), 1e-4);
        }
        // The slot goes to a voice without an instance, and then to a third one.
        bench
            .modulation
            .evaluate(2, 5 << 16 | 9, &Bench::heard(0, true, false));
        let mut audio = [[1f32; 64]];
        for (generation, heard) in [(2, false), (1, true), (3, false), (1, false), (2, false)] {
            audio[0] = [1.0; 64];
            bench.modulation.shape(voice(generation), 2_560, &mut audio);
            let shaped = audio[0].iter().any(|x| *x != 1.0);
            assert_eq!(shaped, heard, "voice {generation}");
        }
    }

    #[test]
    fn voices_that_tick_sees_coming_get_the_same_values() {
        let waves = [KLANG_LFO_SINE, KLANG_LFO_SMOOTH_RANDOM].map(|shape| {
            wave(KLANG_MODULATOR_LFO, |desc| {
                (desc.waveform, desc.rate_hz) = (shape, 9.0);
            })
        });
        let envelope = wave(KLANG_MODULATOR_ENVELOPE, |desc| {
            (desc.attack_ms, desc.release_ms) = (30.0, 20.0);
        });
        let modulator = |index| source(KLANG_MOD_SOURCE_MODULATOR, index);
        let mut routes = vec![
            route(modulator(0), KLANG_MOD_PITCH_SEMITONES),
            route(modulator(1), KLANG_MOD_LOWPASS_OCTAVES),
            route(modulator(2), KLANG_MOD_WEIGHT),
            route(source(KLANG_MOD_SOURCE_RTPC, 4), KLANG_MOD_SPREAD_DEG),
            route(
                source(KLANG_MOD_SOURCE_BUILTIN, KLANG_BUILTIN_AGE_S),
                KLANG_MOD_PAN,
            ),
        ];
        let all = [waves[0], waves[1], envelope];
        let mut ahead = Bench::new(&routes, &all);
        // Only the voice itself knows its distance, so this one is never early.
        routes.push(KlangModRoute {
            scale: 0.0,
            ..route(
                source(KLANG_MOD_SOURCE_BUILTIN, KLANG_BUILTIN_DISTANCE_M),
                KLANG_MOD_PAN,
            )
        });
        let mut alone = Bench::new(&routes, &all);
        for (bench, routes) in [(&mut ahead, 5), (&mut alone, 6)] {
            bench.rtpc(4, KLANG_RTPC_FLAG_INSTANCE, 750.0, 750.0);
            bench.begin(routes);
            let play = Bench::heard(0, true, false);
            bench.modulation.evaluate(2, Bench::ID, &play);
        }
        let mut age = 0;
        for step in 0..200u64 {
            let (real, stopping) = (!(40..90).contains(&step), step >= 150);
            if step == 20 {
                ahead.set(4, 90.0);
                alone.set(4, 90.0);
            }
            // It waits for a moment, and starts again from the beginning.
            if (100..110).contains(&step) {
                for bench in [&mut ahead, &mut alone] {
                    bench.params.advance(bench.now + 64, |_| None);
                    bench.modulation.tick(bench.now, &bench.params);
                    bench.now += 64;
                }
                continue;
            }
            age = if step == 130 { 0 } else { age + 64 };
            let made = [&mut ahead, &mut alone].map(|bench| bench.quantum(age, real, stopping));
            // A lane that comes back or a fade that begins costs a second look, and with it a second
            // step of the filters.
            if [40, 90, 150].contains(&step) {
                assert_eq!(made[0].pitch, made[1].pitch, "{step}");
            } else {
                assert_eq!(made[0], made[1], "{step}");
            }
        }
        assert_eq!((ahead.modulation.runners, alone.modulation.runners), (1, 1));
        for _ in 0..2 {
            ahead.modulation.tick(ahead.now, &ahead.params);
            ahead.now += 64;
        }
        assert_eq!(ahead.modulation.runners, 0);
    }

    #[test]
    fn sums_stay_inside_their_ranges() {
        let constant = source(KLANG_MOD_SOURCE_CONSTANT, 0);
        for (sign, offset) in [(1.0, f32::MAX), (-1.0, f32::MIN)] {
            let routes: Vec<_> = (KLANG_MOD_GAIN_DB..=KLANG_MOD_WEIGHT)
                .flat_map(|target| {
                    [route(constant, target); 2].map(|route| KlangModRoute { offset, ..route })
                })
                .collect();
            let mut bench = Bench::new(&routes, &[]);
            bench.begin(routes.len() as u8);
            let made = bench.quantum(0, true, false);
            let (gain, weight) = if sign > 0.0 {
                (24.0, 1.0)
            } else {
                (-144.0, 1.0)
            };
            assert_eq!((made.gain_db, made.sends), (gain, [gain; 2]));
            assert_eq!((made.pitch, made.weight), (sign * 36.0, weight));
            assert_eq!((made.pan, made.hdr_db), (sign * 2.0, 3.0 + gain));
        }
    }
}
