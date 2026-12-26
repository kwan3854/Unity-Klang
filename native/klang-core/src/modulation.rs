//! Modulation (SPEC 04 sections 5.4 to 5.7): RTPCs that move at their own speed, LFOs, random
//! offsets, envelopes, and the routes from them to the parameters of voices. It runs on the audio
//! clock, so frames of the game do not matter.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G2 fills this module in.

use crate::abi::*;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::rt::Block;
use crate::seat::{Part, Supply};
use crate::snapshots::Params;
use crate::spatial_stage::Placement;
use crate::valid;

/// `KLANG_CAP_MODULATION` once it works.
pub const CAPABILITIES: u32 = 0;

/// Control to audio. Instances announce themselves here before their voices arrive.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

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

/// Modulation on the audio thread. There is one from the first definition on.
#[derive(Debug, Default)]
pub struct Modulation {}

impl Part for Modulation {}

impl Modulation {
    pub fn apply(&mut self, message: &Message, _now: u64, _params: &mut Params) {
        match *message {}
    }

    /// Moves RTPCs and modulators to the quantum that starts at `now`.
    pub fn tick(&mut self, _now: u64, _params: &Params) {}

    /// `KlangInstanceDesc.user_data` of the instance behind `member`, the `user_data` that
    /// `KLANG_INSTANCE_VOICE` has built. Called once, when the voice starts.
    pub fn user_data(&self, _member: u64) -> Option<u64> {
        None
    }

    /// New position and velocity of the voice in `slot`. Called at control rate.
    pub fn moved(&mut self, _slot: usize, _spatial: &KlangSpatialParams) {}

    /// Runs the routes of one voice. Called by `pool.rs` once per quantum, before [`Self::of`].
    pub fn evaluate(&mut self, _slot: usize, _member: u64, _heard: &Heard<'_>) {}

    /// Result of the last [`Self::evaluate`] for `slot`.
    pub fn of(&self, _slot: usize) -> VoiceMod {
        VoiceMod::NEUTRAL
    }

    /// Audio-rate gain of a voice, for `KLANG_MODULATOR_FLAG_AUDIO_RATE`. Its tail may call this after
    /// its slot has gone to another voice. Called by `lane.rs`.
    pub fn shape(&mut self, _voice: KlangVoiceId, _now: u64, _audio: &mut [Block]) {}
}

/// Control half: curves, RTPCs and modulators.
#[derive(Debug)]
pub struct Definitions {
    supply: Supply<Modulation>,
}

impl Definitions {
    pub(crate) fn new(supply: Supply<Modulation>) -> Self {
        Self { supply }
    }

    /// `klang_curve_define`
    pub fn define_curve(&mut self, curve: u32, points: &[f32], _desk: &mut Desk<'_>) -> Outcome {
        check(valid::curve_id(curve) && valid::curve_points(points))?;
        Err(MISSING)
    }

    /// `klang_rtpc_define`
    pub fn define_rtpc(
        &mut self,
        rtpc: u32,
        desc: &KlangRtpcDesc,
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        valid::size_of_struct::<KlangRtpcDesc>(desc.struct_size)?;
        check(valid::rtpc_id(rtpc) && valid::rtpc(desc))?;
        Err(MISSING)
    }

    /// `klang_modulator_define`
    pub fn define_modulator(
        &mut self,
        modulator: u32,
        desc: &KlangModulatorDesc,
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        valid::size_of_struct::<KlangModulatorDesc>(desc.struct_size)?;
        check(valid::modulator_id(modulator) && valid::modulator(desc))?;
        Err(MISSING)
    }

    pub fn heap_bytes(&self) -> usize {
        0
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}
