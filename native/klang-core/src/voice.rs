//! State of one virtual voice (sections 3.2, 3.4 and 3.5): its parameters, its playhead and its
//! edges. Every live voice moves once per quantum, whether it is heard or not, with the same integer
//! arithmetic, so a returning voice is exactly where a real one would be.

use crate::abi::*;
use crate::dsp::{Fade, Playhead};
use crate::rt::{Block, QUANTUM, limit};
use crate::source::Elapsed;
use crate::spatial_stage::{Echoes, Placement};
use crate::store::Kind;
use crate::stream::StreamState;
use core::sync::atomic::{AtomicU32, AtomicU64};
use klang_spatial::EarlyReflection;
float_math!();

/// No lane.
pub(crate) const NO_LANE: u16 = u16::MAX;
/// No sample time.
pub const NEVER: u64 = u64::MAX;

/// A mailbox value and the generation of the voice it was meant for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tagged<T> {
    pub generation: u32,
    pub value: T,
}

/// What the control thread sees of a slot.
#[derive(Debug, Default)]
pub struct Status {
    /// Generation of the last voice that ended here.
    pub ended: AtomicU32,
    /// Generation the fields below describe.
    pub generation: AtomicU32,
    pub state: AtomicU32,
    pub audibility: AtomicU32,
    pub rms: AtomicU32,
    pub score: AtomicU32,
    pub playhead: AtomicU64,
}

/// Slot of a voice id; it may be out of range.
pub fn slot_of(id: u64) -> usize {
    (id as u32 as usize).wrapping_sub(1)
}

pub fn generation_of(id: u64) -> u32 {
    (id >> 32) as u32
}

/// A value on its way to a target, moved once per quantum.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ramp {
    pub value: f32,
    pub target: f32,
    pub left: u32,
}

impl Ramp {
    pub fn at(value: f32) -> Self {
        Self {
            value,
            target: value,
            left: 0,
        }
    }

    pub fn to(&mut self, target: f32, quanta: u32) {
        self.target = target;
        self.left = quanta.max(1);
    }

    #[inline(always)]
    pub fn step(&mut self) -> bool {
        match self.left {
            0 => false,
            1 => {
                self.value = self.target;
                self.left = 0;
                false
            }
            left => {
                self.value += (self.target - self.value) / left as f32;
                self.left = left - 1;
                true
            }
        }
    }
}

/// A fade between silence and full level as a function of the sample clock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub start: i64,
    pub frames: f32,
    pub rising: bool,
    pub curve: Fade,
}

impl Edge {
    pub fn new(start: u64, frames: f32, rising: bool, curve: Fade) -> Self {
        Self {
            start: start as i64,
            // Half a frame acts as a switch.
            frames: frames.max(0.5),
            rising,
            curve,
        }
    }

    /// Argument of the fade curve before sample `now`.
    pub fn position(&self, now: u64) -> f32 {
        let t = limit((now as i64 - self.start) as f32 / self.frames, 0.0, 1.0);
        if self.rising { t } else { 1.0 - t }
    }

    /// Goes on from the present gain, up or down, at a speed of `frames` for the whole way.
    pub fn turned(&self, now: u64, frames: f32, rising: bool) -> Self {
        let x = self.position(now);
        let frames = frames.max(0.5);
        let gone = if rising { x } else { 1.0 - x };
        Self {
            start: now as i64 - (gone * frames) as i64,
            frames,
            rising,
            curve: self.curve,
        }
    }

    /// Falls to silence within `frames` from here.
    pub fn hurried(&self, now: u64, frames: f32) -> Self {
        self.turned(now, frames / self.position(now).max(1e-3), false)
    }

    pub fn done(&self, now: u64) -> bool {
        (now as i64 - self.start) as f32 >= self.frames
    }

    #[inline]
    pub fn apply(&self, now: u64, audio: &mut [Block]) {
        let step = 1.0 / self.frames;
        let t = (now as i64 - self.start + 1) as f32 * step;
        let last = t + step * (QUANTUM - 1) as f32;
        if self.rising && t >= 1.0 || !self.rising && last <= 0.0 {
            return;
        }
        for channel in audio {
            if self.rising {
                self.curve.apply(t, step, channel);
            } else {
                self.curve.apply(1.0 - t, -step, channel);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Free,
    /// Starts at `start`.
    Waiting,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sound {
    Clip,
    Modal,
    Continuous,
    Stream,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Meter {
    pub energy: f64,
    pub peak: f32,
    pub frames: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Voice {
    pub phase: Phase,
    pub sound: Sound,
    pub id: u64,
    pub source: u64,
    pub user_data: u64,
    /// Instance and layer as in `KLANG_INSTANCE_VOICE`, 0 for a voice on its own.
    pub member: u64,
    /// Order of arrival; older voices win ties.
    pub sequence: u32,
    pub flags: u32,
    pub bus: u8,
    pub lane: u16,
    pub wanted: bool,
    /// A ramp is running.
    pub moving: bool,
    pub start: u64,
    /// Start, pause or resume.
    pub edge: Option<Edge>,
    pub pausing: bool,
    /// Since when it rests, while it is paused.
    pub paused: u64,
    pub stop: Option<Edge>,
    /// `KLANG_END_*` once `stop` is over.
    pub reason: u32,

    pub head: Playhead,
    /// Step at the end of this quantum and of the next. The resampler looks ahead, so a change of
    /// pitch is known one quantum before it is heard.
    pub aims: [u64; 2],
    pub source_rate: u32,
    /// Loop passes left, `u32::MAX` for ever.
    pub passes: u32,
    pub wrapped: bool,

    pub gain: Ramp,
    pub pan: Ramp,
    pub width: Ramp,
    /// log2 of the ratio, and log2 of Hz.
    pub pitch: Ramp,
    pub lowpass: Ramp,
    pub highpass: Ramp,
    pub reverb: Ramp,
    pub delay: Ramp,

    pub placement: Option<Placement>,
    pub echoes: Echoes,
    pub near: Ramp,
    pub doppler: Ramp,
    /// Pitch ratio of the modulation, 1 without.
    pub bend: f32,
    /// Speed correction of a voice-chat stream.
    pub stretch: f32,
    /// Length of an authored natural fade in source Q32.32 units.
    pub fade_span: f32,

    pub stream: StreamState,
    pub params: KlangContinuousSynthParams,
    pub elapsed: Elapsed,
    /// A modal voice is silent from here on.
    pub ends: u64,
    /// Time up to which its bank in the pool is current.
    pub banked: u64,

    /// Source level for the score, and its decay per tick while nobody measures it.
    pub level: f32,
    pub sinking: f32,
    pub priority: f32,
    pub audibility: f32,
    pub score: f32,
    /// What HDR adds to audibility and score, in dB. Minus infinity takes the lane away.
    pub lift: f32,
    pub meter: Meter,
    pub pitch_hz: f32,
}

pub(crate) const NEW_VOICE: Voice = Voice {
    phase: Phase::Free,
    sound: Sound::Clip,
    id: 0,
    source: 0,
    user_data: 0,
    member: 0,
    sequence: 0,
    flags: 0,
    bus: 0,
    lane: NO_LANE,
    wanted: false,
    moving: false,
    start: 0,
    edge: None,
    pausing: false,
    paused: 0,
    stop: None,
    reason: KLANG_END_FINISHED,
    head: Playhead {
        position: 0,
        step: 0,
    },
    aims: [0; 2],
    source_rate: 48_000,
    passes: 0,
    wrapped: false,
    gain: ZERO,
    pan: ZERO,
    width: ZERO,
    pitch: ZERO,
    lowpass: ZERO,
    highpass: ZERO,
    reverb: ZERO,
    delay: ZERO,
    placement: None,
    echoes: Echoes {
        taps: [EarlyReflection {
            delay_s: 0.0,
            gain: 0.0,
            pan: 0.0,
        }; 6],
        gain: 0.0,
    },
    near: ZERO,
    doppler: ZERO,
    bend: 1.0,
    stretch: 1.0,
    fade_span: 0.0,
    stream: StreamState::NEW,
    params: NO_PARAMS,
    elapsed: Elapsed {
        played: 0,
        splashes: 0,
        splashed: 0,
    },
    ends: NEVER,
    banked: 0,
    level: 0.0,
    sinking: 1.0,
    priority: 0.0,
    audibility: crate::dsp::SILENCE_DB,
    score: f32::MIN,
    lift: 0.0,
    meter: Meter {
        energy: 0.0,
        peak: 0.0,
        frames: 0,
    },
    pitch_hz: 0.0,
};

pub(crate) const ZERO: Ramp = Ramp {
    value: 0.0,
    target: 0.0,
    left: 0,
};

pub(crate) const NO_PARAMS: KlangContinuousSynthParams = KlangContinuousSynthParams {
    model: 0,
    body_material: 0,
    surface_material: 0,
    flags: 0,
    slide_speed_mps: 0.0,
    normal_force_n: 0.0,
    roughness: 0.0,
    tension: 0.0,
    flow_rate_lps: 0.0,
    splash_litres: 0.0,
    nozzle_pressure_kpa: 0.0,
    turbulence: 0.0,
    pitch_hz: 0.0,
    syllable_rate_hz: 0.0,
    formant_shift: 0.0,
    breathiness: 0.0,
    phrase: 0,
    emotion: 0,
    smoothing_ms: 0.0,
    gain: 0.0,
};

impl Voice {
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    pub fn generation(&self) -> u32 {
        generation_of(self.id)
    }

    /// A fade is over at `end`, and something follows from it.
    pub fn turns(&self, end: u64) -> bool {
        [&self.stop, &self.edge]
            .into_iter()
            .flatten()
            .any(|edge| edge.done(end))
    }

    pub fn curve(&self) -> Fade {
        self.edge.map_or(Fade::EqualPower, |edge| edge.curve)
    }

    /// Pitch ratio without the sample rates.
    pub fn ratio(&self) -> f32 {
        limit(
            self.pitch.value.exp2() * self.doppler.value * self.stretch * self.bend,
            1.0 / 32.0,
            32.0,
        )
    }

    pub fn target_step(&self, sample_rate: u32) -> u64 {
        Playhead::step_for(self.ratio(), self.source_rate, sample_rate)
    }

    /// Moves every parameter to its value at the end of the quantum.
    #[inline]
    pub fn glide(&mut self, sample_rate: u32) {
        self.aims = [self.aims[1]; 2];
        if !self.moving {
            return;
        }
        let ramps = [
            &mut self.gain,
            &mut self.pan,
            &mut self.width,
            &mut self.pitch,
            &mut self.lowpass,
            &mut self.highpass,
            &mut self.reverb,
            &mut self.delay,
            &mut self.near,
            &mut self.doppler,
        ];
        self.moving = ramps
            .into_iter()
            .fold(false, |moving, ramp| ramp.step() | moving);
        self.aims[1] = self.target_step(sample_rate);
    }

    /// Moves the playhead over the samples from `offset` on.
    #[inline]
    pub fn advance(&mut self, offset: usize, region: Option<(u32, u32)>) {
        let delta = self.delta();
        self.head.advance((QUANTUM - offset) as u64, delta);
        self.head.step = self.aims[0];
        if let Some((start, end)) = region {
            self.wrap(start, end);
        }
    }

    #[inline(always)]
    pub fn delta(&self) -> i64 {
        (self.aims[0].wrapping_sub(self.head.step) as i64) / QUANTUM as i64
    }

    pub fn wrap(&mut self, start: u32, end: u32) {
        let (start, end) = (u64::from(start) << 32, u64::from(end) << 32);
        if self.passes == 0 || self.head.position < end || end <= start {
            return;
        }
        let length = end - start;
        let mut taken = (self.head.position - start) / length.max(1);
        if self.passes != u32::MAX {
            taken = taken.min(u64::from(self.passes));
            self.passes -= taken as u32;
        }
        self.head.position -= taken * length;
        self.wrapped = true;
    }

    /// Lets `frames` samples pass at the present speed. Returns false if a clip of `length` frames
    /// is over by then.
    pub fn catch_up(&mut self, frames: u64, region: (u32, u32), length: u64) -> bool {
        let mut position =
            u128::from(self.head.position) + u128::from(self.head.step) * u128::from(frames);
        let (start, end) = (u128::from(region.0) << 32, u128::from(region.1) << 32);
        if self.passes > 0 && position >= end && end > start {
            let length = end - start;
            let mut taken = (position - start) / length.max(1);
            if self.passes != u32::MAX {
                taken = taken.min(u128::from(self.passes));
                self.passes -= taken as u32;
            }
            position -= taken * length;
            self.wrapped = true;
        }
        let over = position >= u128::from(length) << 32;
        self.head.position = if over { length << 32 } else { position as u64 };
        !over
    }

    /// Event of this voice.
    pub fn event(&self, kind: u32, sample_time: u64) -> KlangEvent {
        KlangEvent {
            kind,
            sample_time,
            voice: self.id,
            user_data: self.user_data,
            ..Default::default()
        }
    }
}

impl Voice {
    /// Whether the voice reads this asset.
    pub fn plays(&self, kind: Kind, id: u64) -> bool {
        let same = match kind {
            Kind::Clip => self.sound == Sound::Clip,
            Kind::Stream => self.sound == Sound::Stream,
            // A patch is copied when it is struck.
            _ => false,
        };
        same && self.source == id
    }
}
