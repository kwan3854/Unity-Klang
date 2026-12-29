//! All voices of an engine (sections 3.1 and 3.3): commands, the choice of real voices, and tails.
//!
//! Stealing a voice turns its lane into a tail: a frozen copy that fades out on its own while the
//! voice goes on silently.

use crate::abi::*;
use crate::dsp::{Fade, db_to_gain, gain_to_db};
use crate::events::Outbox;
use crate::field::Ranked;
use crate::graph::Route;
use crate::lane::{
    Batch, Context, HITS, Hit, Kit, Lane, Owner, STEAL_MS, TICK, begin, deliver, patch, strike,
};
use crate::live::Stage;
use crate::modulation::{Heard, VoiceMod};
use crate::parts::{Parts, Shape};
use crate::resample::Scratch;
use crate::rt::{QUANTUM, at, limit, quanta};
use crate::source::{Continuous, Modal, Synth, continuous_level, strike_level};
use crate::spatial_stage::{Echoes, place};
use crate::store::{Assets, Kind};
use crate::stream::StreamPlan;
use crate::sync::BankReader;
use crate::voice::{
    Edge, NEVER, NEW_VOICE, NO_LANE, Phase, Ramp, Sound, Status, Tagged, Voice, slot_of,
};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::sync::atomic::Ordering;
float_math!();

const REAL: usize = KLANG_MAX_REAL_VOICES_1_1 as usize;
/// Lanes beyond the real voices, for fades of stolen ones.
const TAILS: usize = 32;
/// Fade of a tail that has to go at once. Rounding may add a frame, and it has to be over at the end
/// of the quantum.
const HURRY: f32 = (QUANTUM - 1) as f32;
/// Voices below this audibility are virtual even if lanes are free.
const FLOOR_DB: f32 = -70.0;
/// Advantage of a voice that is already real.
const HOLD_DB: f32 = 3.0;

/// All voices of an engine.
pub struct Pool {
    kit: Kit,
    capacity: usize,
    most: usize,
    voices: Box<[Voice]>,
    lanes: Box<[Lane]>,
    batch: Box<Batch>,
    /// Modal bodies of voices nobody hears, by slot.
    banks: Box<[Modal]>,
    hits: Box<[[Hit; HITS]]>,
    /// Slots in use: the first `count` entries.
    live: Box<[u16]>,
    count: usize,
    real: usize,
    sequence: u32,
    /// The choice of real voices is out of date.
    stale: bool,
    /// HDR has left its mark on voices.
    lifted: bool,
    spatial: BankReader<Tagged<KlangSpatialParams>>,
    acoustic: BankReader<Tagged<KlangAcousticState>>,
    continuous: BankReader<Tagged<KlangContinuousSynthParams>>,
    board: Arc<[Status]>,
    seed: u32,
    doppler_step: f32,
    space_step: f32,
    pub stolen: u64,
    pub underruns: u64,
}

impl core::fmt::Debug for Pool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Pool")
            .field("live", &self.count)
            .field("real", &self.real)
            .finish_non_exhaustive()
    }
}

/// Ends of the voice mailboxes and the status board that the pool needs.
#[derive(Debug)]
pub struct Links {
    pub spatial: BankReader<Tagged<KlangSpatialParams>>,
    pub acoustic: BankReader<Tagged<KlangAcousticState>>,
    pub continuous: BankReader<Tagged<KlangContinuousSynthParams>>,
    pub board: Arc<[Status]>,
}

impl Pool {
    pub fn new(sample_rate: u32, slots: usize, most: usize, seed: u32, links: Links) -> Self {
        let rate = sample_rate as f32;
        let tick_s = TICK as f32 / rate;
        Self {
            kit: Kit::new(sample_rate),
            capacity: most.min(REAL),
            most: most.min(REAL),
            voices: vec![NEW_VOICE; slots].into_boxed_slice(),
            lanes: (0..most.min(REAL) + TAILS)
                .map(|index| Lane::new(sample_rate, index as u16))
                .collect(),
            batch: Batch::new(),
            banks: vec![Modal::new(sample_rate); slots].into_boxed_slice(),
            hits: vec![
                [Hit {
                    at: NEVER,
                    trigger: KlangModalTrigger::default(),
                }; HITS];
                slots
            ]
            .into_boxed_slice(),
            live: vec![0; slots].into_boxed_slice(),
            count: 0,
            real: 0,
            sequence: 0,
            stale: false,
            lifted: false,
            spatial: links.spatial,
            acoustic: links.acoustic,
            continuous: links.continuous,
            board: links.board,
            seed,
            doppler_step: 1.0 - (-tick_s / 0.030).exp(),
            space_step: 1.0 - (-core::f32::consts::LN_10 * tick_s / 0.020).exp(),
            stolen: 0,
            underruns: 0,
        }
    }

    pub(crate) fn with_tier(mut self, tier: KlangCapabilityTier) -> Self {
        self.set_tier(tier);
        self
    }

    pub(crate) fn set_tier(&mut self, tier: KlangCapabilityTier) {
        self.most = tier.voice_budget(self.capacity);
        let ms = if tier == KlangCapabilityTier::Full {
            STEAL_MS
        } else {
            8.0
        };
        self.kit.steal = ms * self.kit.sample_rate as f32 / 1_000.0;
        self.stale = true;
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.voices)
            + size_of_val(&*self.lanes)
            + self
                .lanes
                .iter()
                .map(|lane| lane.space.heap_bytes())
                .sum::<usize>()
            + size_of_val(&*self.banks)
            + size_of_val(&*self.hits)
            + size_of_val(&*self.live)
            + size_of_val(&*self.board)
            + size_of::<Scratch>()
            + size_of::<Batch>()
    }

    /// Real voices and virtual ones.
    pub fn counts(&self) -> (usize, usize) {
        (self.real, self.count.saturating_sub(self.real))
    }

    /// PCM streams that have a voice.
    pub fn streaming(&self) -> usize {
        self.slots()
            .filter_map(|slot| self.voices.get(slot))
            .filter(|voice| voice.sound == Sound::Stream && voice.phase != Phase::Free)
            .count()
    }

    fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.live
            .iter()
            .take(self.count)
            .map(|slot| usize::from(*slot))
    }

    /// Voices that have not ended, in no order. For telemetry.
    pub(crate) fn living(&self) -> impl Iterator<Item = &Voice> + '_ {
        self.slots().filter_map(|slot| self.voices.get(slot))
    }

    /// Slot of a voice that is still alive.
    fn find(&self, id: u64) -> Option<usize> {
        let slot = slot_of(id);
        let voice = self.voices.get(slot)?;
        (voice.phase != Phase::Free && voice.id == id).then_some(slot)
    }

    // ---- Commands ---------------------------------------------------------------------------

    /// Starts a voice at `start`, or as soon as possible if that is 0 or past.
    pub fn play(&mut self, command: &KlangVoiceCommand, start: u64, cx: &mut Context<'_>) {
        let slot = slot_of(command.voice);
        let sound = match command.source_kind {
            KLANG_SOURCE_CLIP => Sound::Clip,
            KLANG_SOURCE_MODAL => Sound::Modal,
            KLANG_SOURCE_CONTINUOUS => Sound::Continuous,
            _ => Sound::Stream,
        };
        let Some(old) = self.voices.get(slot) else {
            return;
        };
        if old.phase != Phase::Free {
            self.finish(slot, KLANG_END_REPLACED, cx.now, cx);
        }
        self.sequence = self.sequence.wrapping_add(1);
        let now = cx.now;
        let rate = self.kit.sample_rate;
        let late = if start == 0 {
            0
        } else {
            now.saturating_sub(start)
        };
        let begins = start.max(now);
        let log = |hz: f32| hz.max(1.0).log2();
        let curve = Fade::from_abi(command.fade_curve).unwrap_or(Fade::EqualPower);
        let mut voice = Voice {
            phase: Phase::Waiting,
            sound,
            id: command.voice,
            source: command.source,
            user_data: command.user_data,
            sequence: self.sequence,
            flags: command.flags,
            bus: command.bus as u8,
            start: begins,
            source_rate: rate,
            passes: command.loop_count as u32,
            gain: Ramp::at(command.gain),
            pan: Ramp::at(command.pan),
            width: Ramp::at(command.width),
            pitch: Ramp::at(command.pitch.max(0.01).log2()),
            lowpass: Ramp::at(log(command.lowpass_hz)),
            highpass: Ramp::at(log(command.highpass_hz)),
            reverb: Ramp::at(command.reverb_send),
            delay: Ramp::at(command.delay_send),
            near: Ramp::at(1.0),
            doppler: Ramp::at(1.0),
            priority: 0.5 * command.priority as f32,
            ..NEW_VOICE
        };
        if voice.has(KLANG_VOICE_FLAG_INSTANCE) {
            voice.member = command.user_data;
            let modulation = cx.parts.modulation.get();
            let own = modulation.and_then(|modulation| modulation.user_data(voice.member));
            voice.user_data = own.unwrap_or(voice.member);
        }
        let mut over = false;
        match sound {
            Sound::Clip => {
                let Some(clip) = cx.assets.clips.get(command.source) else {
                    self.enter(slot, voice);
                    return self.finish(slot, KLANG_END_SOURCE_DESTROYED, now, cx);
                };
                voice.source_rate = clip.sample_rate;
                voice.head.position = command.source_offset_frames.min(clip.frames) << 32;
                if voice.head.frame() >= clip.region.end {
                    voice.passes = 0;
                }
            }
            Sound::Stream => {
                if let Some(stream) = cx.assets.streams.get(command.source) {
                    voice.source_rate = stream.sample_rate;
                    voice.head.position = u64::from(stream.released()) << 32;
                }
            }
            Sound::Modal => {
                if let Some(bank) = self.banks.get_mut(slot) {
                    *bank = Modal::new(rate);
                }
                voice.banked = begins;
            }
            Sound::Continuous => {}
        }
        // Doppler belongs to the pitch from the first sample on.
        self.locate(&mut voice, slot, true, cx);
        modulate(&mut voice, slot, now, cx.parts);
        let step = voice.target_step(rate);
        if sound == Sound::Clip
            && voice.passes == 0
            && voice.has(KLANG_VOICE_FLAG_FADE_AT_END)
            && let Some(clip) = cx.assets.clips.get(voice.source)
        {
            let remaining = (clip.frames << 32).saturating_sub(voice.head.position);
            let requested = command.fade_out_ms * 0.001 * rate as f32 * step as f32;
            voice.fade_span = requested.min(remaining as f32);
        }
        voice.head.step = step;
        voice.aims = [step; 2];
        if late > 0 {
            cx.outbox.event(KlangEvent {
                value: late as f32,
                ..voice.event(KLANG_EVENT_VOICE_LATE_START, now)
            });
            if voice.has(KLANG_VOICE_FLAG_CATCH_UP)
                && let Some(clip) = cx.assets.clips.get(command.source)
            {
                let region = (clip.region.start, clip.region.end);
                over = !voice.catch_up(late, region, clip.frames);
            }
        }
        let fade_in = command.fade_in_ms * 0.001 * rate as f32;
        voice.edge = if fade_in > 0.0 {
            let edge = self.kit.edge;
            let curve = curve.gentle(fade_in, edge);
            Some(Edge::new(begins, fade_in.max(edge), true, curve))
        } else if voice.head.position != 0
            && sound == Sound::Clip
            && !voice.has(KLANG_VOICE_FLAG_HARD_CUT)
        {
            Some(Edge::new(begins, self.kit.edge, true, Fade::Linear))
        } else {
            None
        };
        if command.stop_sample != 0 {
            let fade = self.fade_out(command.fade_out_ms, voice.flags);
            voice.stop = Some(Edge::new(
                command.stop_sample.max(begins),
                fade,
                false,
                curve.gentle(fade, self.kit.edge),
            ));
            voice.reason = KLANG_END_STOPPED;
        }
        if voice.has(KLANG_VOICE_FLAG_START_PAUSED) {
            voice.phase = Phase::Paused;
            voice.paused = now;
        }
        self.enter(slot, voice);
        if over {
            self.finish(slot, KLANG_END_FINISHED, now, cx);
        }
    }

    fn enter(&mut self, slot: usize, voice: Voice) {
        if let Some(entry) = self.voices.get_mut(slot) {
            *entry = voice;
        }
        if let Some(entry) = self.live.get_mut(self.count) {
            *entry = slot as u16;
            self.count += 1;
        }
        if let Some(hits) = self.hits.get_mut(slot) {
            hits.iter_mut().for_each(|hit| hit.at = NEVER);
        }
    }

    fn fade_out(&self, ms: f32, flags: u32) -> f32 {
        let frames = limit(ms, 0.0, 3.6e6) * 0.001 * self.kit.sample_rate as f32;
        if flags & KLANG_VOICE_FLAG_HARD_CUT != 0 {
            frames
        } else {
            frames.max(self.kit.edge)
        }
    }

    /// Hits a modal voice at `at`, or as soon as possible.
    pub fn strike(&mut self, id: u64, trigger: &KlangModalTrigger, now: u64) {
        let Some(slot) = self.find(id) else { return };
        let (Some(voice), Some(hits)) = (self.voices.get_mut(slot), self.hits.get_mut(slot)) else {
            return;
        };
        if voice.sound != Sound::Modal {
            return;
        }
        let at = trigger.strike_sample.max(now).max(voice.start);
        // With every place taken, the last hit makes room.
        let latest = hits.iter_mut().max_by_key(|hit| hit.at);
        if let Some(hit) = latest {
            *hit = Hit {
                at,
                trigger: *trigger,
            };
        }
        voice.level = voice.level.max(strike_level(trigger));
        if voice.lane == NO_LANE {
            self.stale = true;
        }
    }

    /// Applies any command but PLAY and STOP_BUS. `at` is the time of a stop.
    pub fn command(&mut self, command: &KlangVoiceCommand, at: u64, cx: &mut Context<'_>) {
        let Some(slot) = self.find(command.voice) else {
            return;
        };
        match command.kind {
            KLANG_VOICE_CMD_STOP => {
                let curve = Fade::from_abi(command.fade_curve);
                self.stop(slot, at, command.fade_out_ms, curve, KLANG_END_STOPPED, cx);
            }
            KLANG_VOICE_CMD_SET_PARAMS => self.set_params(slot, command, cx.now),
            KLANG_VOICE_CMD_PAUSE => self.pause(slot, command.fade_out_ms, cx.now),
            KLANG_VOICE_CMD_RESUME => self.resume(slot, command.fade_in_ms, cx.now),
            KLANG_VOICE_CMD_SEEK => self.seek(slot, command.source_offset_frames, cx),
            _ => {}
        }
    }

    fn stop(
        &mut self,
        slot: usize,
        at: u64,
        fade_ms: f32,
        curve: Option<Fade>,
        reason: u32,
        cx: &mut Context<'_>,
    ) {
        let Some(voice) = self.voices.get(slot).copied() else {
            return;
        };
        let at = at.max(cx.now);
        let silent = match voice.phase {
            Phase::Waiting => at <= voice.start,
            Phase::Paused => true,
            _ => false,
        };
        if silent {
            return self.finish(slot, reason, cx.now, cx);
        }
        let frames = self.fade_out(fade_ms, voice.flags);
        let curve = curve.unwrap_or(Fade::EqualPower);
        let new = Edge::new(at, frames, false, curve.gentle(frames, self.kit.edge));
        let edge = match voice.stop {
            // Already fading: only a faster fade changes anything.
            Some(old) if old.start <= cx.now as i64 => {
                let faster = old.turned(cx.now, frames, false);
                if faster.start as f32 + faster.frames < old.start as f32 + old.frames {
                    faster
                } else {
                    old
                }
            }
            // The earlier of two scheduled stops wins.
            Some(old) if old.start < at as i64 => old,
            _ => new,
        };
        if let Some(voice) = self.voices.get_mut(slot) {
            (voice.stop, voice.reason) = (Some(edge), reason);
        }
    }

    /// Fades a voice out and ends it with `reason`.
    pub fn end(&mut self, id: u64, fade_ms: f32, reason: u32, cx: &mut Context<'_>) {
        if let Some(slot) = self.find(id) {
            self.stop(slot, cx.now, fade_ms, None, reason, cx);
        }
    }

    pub fn stop_bus(
        &mut self,
        bus: usize,
        at: u64,
        fade_ms: f32,
        curve: Option<Fade>,
        route: &Route,
        cx: &mut Context<'_>,
    ) {
        self.each(|pool, slot| {
            let below = pool
                .voices
                .get(slot)
                .is_some_and(|voice| route.is_below(usize::from(voice.bus), bus));
            if below {
                pool.stop(slot, at, fade_ms, curve, KLANG_END_STOPPED, cx);
            }
        });
    }

    pub fn stop_all(&mut self, fade_ms: f32, cx: &mut Context<'_>) {
        let now = cx.now;
        self.each(|pool, slot| pool.stop(slot, now, fade_ms, None, KLANG_END_STOPPED, cx));
    }

    /// Calls `act` for every live slot; the voice may end in it.
    fn each(&mut self, mut act: impl FnMut(&mut Self, usize)) {
        for index in (0..self.count).rev() {
            let slot = usize::from(at(&self.live, index));
            act(self, slot);
        }
    }

    fn set_params(&mut self, slot: usize, command: &KlangVoiceCommand, now: u64) {
        let mask = command.param_mask;
        if mask & KLANG_VOICE_PARAM_BUS != 0
            && self
                .voices
                .get(slot)
                .is_some_and(|voice| u32::from(voice.bus) != command.bus)
        {
            // The old bus gets the fade-out, the new one the fade-in.
            self.fork(slot, now);
        }
        let steps = quanta(command.ramp_ms, self.kit.sample_rate as f32);
        let sample_rate = self.kit.sample_rate;
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        // Nothing to glide from before the first sample and during a pause.
        let still = matches!(voice.phase, Phase::Waiting | Phase::Paused);
        let log = |hz: f32| hz.max(1.0).log2();
        let ramps = [
            (KLANG_VOICE_PARAM_GAIN, &mut voice.gain, command.gain),
            (
                KLANG_VOICE_PARAM_PITCH,
                &mut voice.pitch,
                log2_ratio(command.pitch),
            ),
            (KLANG_VOICE_PARAM_PAN, &mut voice.pan, command.pan),
            (KLANG_VOICE_PARAM_WIDTH, &mut voice.width, command.width),
            (
                KLANG_VOICE_PARAM_LOWPASS,
                &mut voice.lowpass,
                log(command.lowpass_hz),
            ),
            (
                KLANG_VOICE_PARAM_HIGHPASS,
                &mut voice.highpass,
                log(command.highpass_hz),
            ),
            (
                KLANG_VOICE_PARAM_REVERB_SEND,
                &mut voice.reverb,
                command.reverb_send,
            ),
            (
                KLANG_VOICE_PARAM_DELAY_SEND,
                &mut voice.delay,
                command.delay_send,
            ),
        ];
        for (bit, ramp, value) in ramps {
            if mask & bit != 0 {
                if still {
                    *ramp = Ramp::at(value);
                } else {
                    ramp.to(value, steps);
                }
                voice.moving = true;
            }
        }
        if still {
            let step = voice.target_step(sample_rate);
            voice.head.step = step;
            voice.aims = [step; 2];
        }
        if mask & KLANG_VOICE_PARAM_PRIORITY != 0 {
            voice.priority = 0.5 * command.priority as f32;
        }
        if mask & KLANG_VOICE_PARAM_BUS != 0 {
            voice.bus = command.bus as u8;
        }
        if mask & KLANG_VOICE_PARAM_LOOP_COUNT != 0 {
            voice.passes = command.loop_count as u32;
        }
    }

    fn pause(&mut self, slot: usize, fade_ms: f32, now: u64) {
        let Some(flags) = self.voices.get(slot).map(|voice| voice.flags) else {
            return;
        };
        let frames = self.fade_out(fade_ms, flags);
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        match voice.phase {
            Phase::Waiting => {
                voice.phase = Phase::Paused;
                voice.paused = now;
            }
            Phase::Playing if !voice.pausing => {
                voice.pausing = true;
                voice.edge = Some(match voice.edge {
                    Some(edge) => edge.turned(now, frames, false),
                    None => Edge::new(now, frames, false, Fade::EqualPower),
                });
            }
            _ => {}
        }
    }

    fn resume(&mut self, slot: usize, fade_ms: f32, now: u64) {
        let Some(flags) = self.voices.get(slot).map(|voice| voice.flags) else {
            return;
        };
        let frames = self.fade_out(fade_ms, flags);
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        if voice.phase == Phase::Paused {
            voice.phase = Phase::Waiting;
            voice.start = now;
            // Its body goes on ringing where the pause caught it.
            let pause = now.saturating_sub(voice.paused);
            voice.banked += pause;
            if voice.ends != NEVER {
                voice.ends += pause;
            }
            // What was never heard starts like any other voice, without a fade.
            let fresh = fade_ms <= 0.0
                && match voice.sound {
                    Sound::Clip => voice.head.position == 0,
                    Sound::Stream => false,
                    Sound::Modal | Sound::Continuous => voice.elapsed.played == 0,
                };
            voice.edge = (!fresh).then(|| {
                let curve = if fade_ms > 0.0 {
                    voice.curve()
                } else {
                    Fade::Linear
                };
                Edge::new(now, frames, true, curve)
            });
        } else if voice.pausing {
            voice.edge = voice.edge.map(|edge| edge.turned(now, frames, true));
        }
        voice.pausing = false;
    }

    fn seek(&mut self, slot: usize, frame: u64, cx: &mut Context<'_>) {
        self.fork(slot, cx.now);
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        if voice.sound == Sound::Clip
            && let Some(clip) = cx.assets.clips.get(voice.source)
        {
            voice.head.position = frame.min(clip.frames) << 32;
            voice.wrapped = false;
            if voice.head.frame() >= clip.region.end {
                voice.passes = 0;
            }
        }
    }

    /// Silences every voice whose source is leaving. [`Self::uses`] tells when that is done.
    pub fn retire(&mut self, cx: &mut Context<'_>) {
        let now = cx.now;
        self.each(|pool, slot| {
            let leaving = pool
                .voices
                .get(slot)
                .is_some_and(|voice| match voice.sound {
                    Sound::Clip => cx.assets.clips.is_leaving(voice.source),
                    Sound::Stream => cx.assets.streams.is_leaving(voice.source),
                    // A patch is copied when it is struck.
                    Sound::Modal | Sound::Continuous => false,
                });
            if leaving {
                let reason = KLANG_END_SOURCE_DESTROYED;
                pool.stop(slot, now, STEAL_MS, None, reason, cx);
            }
        });
    }

    /// Whether any voice or tail still reads the asset.
    pub fn uses(&self, kind: Kind, id: u64) -> bool {
        let voice = |slot: usize| {
            self.voices
                .get(slot)
                .is_some_and(|voice| voice.phase != Phase::Free && voice.plays(kind, id))
        };
        self.slots().any(voice)
            || self
                .lanes
                .iter()
                .any(|lane| lane.owner == Owner::Tail && lane.voice.plays(kind, id))
    }

    // ---- Lanes ------------------------------------------------------------------------------

    fn free_lane(&self) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.owner == Owner::Free)
    }

    /// The lane without a voice that is nearest to silence.
    fn quietest_tail(&self) -> Option<usize> {
        self.lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| matches!(lane.owner, Owner::Tail | Owner::Echo))
            .min_by(|(_, a), (_, b)| a.peak.total_cmp(&b.peak))
            .map(|(index, _)| index)
    }

    /// Takes the lane away from a voice and lets it fade out.
    fn detach(&mut self, slot: usize, now: u64) {
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        let index = core::mem::replace(&mut voice.lane, NO_LANE);
        let Some(lane) = self.lanes.get_mut(usize::from(index)) else {
            return;
        };
        self.real = self.real.saturating_sub(1);
        if voice.sound == Sound::Modal
            && let (Synth::Modal(body), Some(bank)) = (&lane.synth, self.banks.get_mut(slot))
        {
            *bank = *body;
            voice.banked = now;
        }
        let Some(gains) = lane.levels else {
            // It has not made a sound yet.
            lane.owner = Owner::Free;
            return;
        };
        let loud = gains
            .flat
            .iter()
            .fold(gains.space, |loud, gain| loud.max(gain.abs()));
        lane.peak = loud * voice.level.max(1e-4);
        lane.owner = Owner::Tail;
        lane.voice = *voice;
        lane.fade = Some(match lane.fade {
            Some(fade) => fade.turned(now, self.kit.steal, false),
            None => Edge::new(now, self.kit.steal, false, Fade::EqualPower),
        });
    }

    /// Before a jump: what was playing fades out in a lane of its own, and the voice fades in again.
    fn fork(&mut self, slot: usize, now: u64) {
        let Some(index) = self.voices.get(slot).map(|voice| voice.lane) else {
            return;
        };
        if index == NO_LANE {
            return;
        }
        // A lane is free unless all tails are taken.
        let Some(place) = self.free_lane().or_else(|| self.quietest_tail()) else {
            return;
        };
        self.detach(slot, now);
        self.attach(slot, place, now);
    }

    fn attach(&mut self, slot: usize, place: usize, now: u64) {
        let (Some(voice), Some(lane)) = (self.voices.get_mut(slot), self.lanes.get_mut(place))
        else {
            return;
        };
        let synth = match voice.sound {
            Sound::Modal => {
                let mut body = match self.banks.get(slot) {
                    Some(bank) => *bank,
                    None => Modal::new(self.kit.sample_rate),
                };
                body.skip(now.saturating_sub(voice.banked));
                Synth::Modal(body)
            }
            Sound::Continuous => {
                self.seed = self
                    .seed
                    .wrapping_mul(0x9E37_79B1)
                    .wrapping_add(voice.sequence);
                Synth::Continuous(Continuous::new(self.kit.sample_rate, self.seed))
            }
            _ => Synth::None,
        };
        // A voice that starts now has its own edge.
        let begins = voice.start >= now;
        let fade = (!begins).then(|| Edge::new(now, self.kit.steal, true, Fade::EqualPower));
        lane.begin(Owner::Voice, fade, synth);
        voice.lane = place as u16;
        self.real += 1;
    }

    /// Ends a voice now. If it is heard, a tail finishes the sound.
    fn finish(&mut self, slot: usize, reason: u32, time: u64, cx: &mut Context<'_>) {
        let Some(voice) = self.voices.get(slot).copied() else {
            return;
        };
        if voice.phase == Phase::Free {
            return;
        }
        self.detach(slot, cx.now);
        cx.outbox.event(KlangEvent {
            detail: reason,
            ..voice.event(KLANG_EVENT_VOICE_ENDED, time)
        });
        if let Some(voice) = self.voices.get_mut(slot) {
            voice.phase = Phase::Free;
        }
        if let Some(status) = self.board.get(slot) {
            status
                .state
                .store(KLANG_VOICE_STATE_ENDED, Ordering::Relaxed);
            status.ended.store(voice.generation(), Ordering::Release);
        }
        let place = self.slots().position(|live| live == slot);
        if let Some(place) = place {
            self.count -= 1;
            let last = at(&self.live, self.count);
            if let Some(entry) = self.live.get_mut(place) {
                *entry = last;
            }
        }
        self.stale = true;
    }

    // ---- Control rate -----------------------------------------------------------------------

    /// Reads the mailboxes of a voice and finds out how the listener hears it.
    fn locate(&mut self, voice: &mut Voice, slot: usize, jump: bool, cx: &mut Context<'_>) {
        let generation = voice.generation();
        if voice.sound == Sound::Continuous
            && let Some(tagged) = self.continuous.read(slot)
            && tagged.generation == generation
        {
            let litres = tagged.value.splash_litres;
            if litres > 0.0 && litres != voice.params.splash_litres {
                voice.elapsed.splashes = voice.elapsed.splashes.wrapping_add(1);
                voice.elapsed.splashed = voice.elapsed.played;
            }
            voice.params = tagged.value;
        }
        if !voice.has(KLANG_VOICE_FLAG_SPATIAL) {
            return;
        }
        let Some(tagged) = self.spatial.read(slot) else {
            return;
        };
        if tagged.generation != generation {
            return;
        }
        let own = self.acoustic.read(slot);
        let own = own.filter(|state| state.generation == generation);
        let room = own.map(|state| &state.value).or(cx.room);
        let mut params = &tagged.value;
        let spread;
        if voice.member != 0
            && let Some(modulation) = cx.parts.modulation.get_mut()
        {
            modulation.moved(slot, params);
            let degrees = params.spread_deg + modulation.of(slot).spread;
            spread = KlangSpatialParams {
                spread_deg: limit(degrees, 0.0, 360.0),
                ..*params
            };
            params = &spread;
        }
        let paths = cx.parts.paths.get_mut();
        let placement = paths
            .and_then(|paths| paths.place(voice.id, params, cx.listener, room, cx.curves))
            .unwrap_or_else(|| place(params, cx.listener, room, cx.curves));
        voice.echoes = Echoes::of(room);
        let first = voice.placement.replace(placement).is_none();
        // Chat keeps its pitch, whatever the speed of the talkers.
        let doppler = if voice.sound == Sound::Stream {
            1.0
        } else {
            placement.doppler
        };
        if first || jump {
            voice.near = Ramp::at(placement.gain);
            voice.doppler = Ramp::at(doppler);
            voice.moving = true;
            return;
        }
        let quanta = (TICK / QUANTUM as u64) as u32;
        let mut toward = |ramp: &mut Ramp, target: f32, share: f32, snap: f32| {
            let next = ramp.target + (target - ramp.target) * share;
            let next = if (next - target).abs() < snap {
                target
            } else {
                next
            };
            if next != ramp.target || ramp.left > 0 {
                ramp.to(next, quanta);
                voice.moving = true;
            }
        };
        toward(&mut voice.near, placement.gain, self.space_step, 1e-5);
        toward(&mut voice.doppler, doppler, self.doppler_step, 1e-6);
    }

    /// Finds the loudness and the score of a voice.
    fn rate(&mut self, slot: usize, jump: bool, cx: &mut Context<'_>) {
        let Some(mut voice) = self.voices.get(slot).copied() else {
            return;
        };
        self.locate(&mut voice, slot, jump, cx);
        let level = match voice.sound {
            Sound::Clip => cx.assets.clips.get(voice.source).map_or(0.0, |clip| {
                clip.rms_at(voice.head.frame(), voice.passes > 0)
            }),
            Sound::Stream => voice.stream.level,
            Sound::Continuous => continuous_level(&voice.params),
            Sound::Modal => {
                voice.level *= voice.sinking;
                voice.level
            }
        };
        voice.level = level;
        let space = voice.placement.map_or(1.0, |placement| placement.audible());
        let chain = at(cx.chain, usize::from(voice.bus));
        let swell = if voice.member == 0 {
            1.0
        } else {
            let own = modulation_of(cx.parts, slot, &voice);
            db_to_gain(own.gain_db) * own.weight
        };
        voice.audibility = gain_to_db(voice.gain.target * space * chain * level * swell);
        voice.score = voice.audibility + voice.priority;
        if let Some(entry) = self.voices.get_mut(slot) {
            *entry = voice;
        }
    }

    /// Moves the HDR window by one quantum, and finds out before a choice of real voices what it does
    /// to each.
    fn weigh(&mut self, choice: bool, parts: &mut Parts) {
        let on = parts.hdr.is_on();
        if !on && !self.lifted {
            return;
        }
        for slot in self.slots() {
            if let Some(voice) = self.voices.get(slot)
                && voice.phase == Phase::Playing
                && parts.hdr.covers(usize::from(voice.bus))
            {
                let own = modulation_of(parts, slot, voice).hdr_db;
                parts.hdr.observe(voice.audibility + own);
            }
        }
        parts.hdr.step();
        if on && !choice {
            return;
        }
        for index in 0..self.count {
            let slot = usize::from(at(&self.live, index));
            let Some(voice) = self.voices.get_mut(slot) else {
                continue;
            };
            voice.lift = 0.0;
            if parts.hdr.covers(usize::from(voice.bus)) {
                let own = modulation_of(parts, slot, voice).hdr_db;
                let (gain_db, knee) = parts.hdr.gain(own, voice.audibility + own);
                voice.lift = if knee > 0.0 {
                    gain_db
                } else {
                    f32::NEG_INFINITY
                };
            }
        }
        self.lifted = on;
    }

    /// Chooses the voices that deserve a lane.
    fn select(&mut self, now: u64) {
        // The best so far as a heap with the worst of them on top.
        let mut best = Best::new(self.most);
        for index in 0..self.count {
            let slot = usize::from(at(&self.live, index));
            let Some(voice) = self.voices.get_mut(slot) else {
                continue;
            };
            voice.wanted = false;
            if voice.phase != Phase::Playing {
                continue;
            }
            let real = voice.lane != NO_LANE;
            let score = if voice.has(KLANG_VOICE_FLAG_NEVER_VIRTUAL) {
                u32::MAX
            } else {
                let (bonus, floor) = if real {
                    (HOLD_DB, FLOOR_DB - HOLD_DB)
                } else {
                    (0.0, FLOOR_DB)
                };
                let fading = voice.stop.is_some_and(|stop| stop.position(now) < 1.0);
                if voice.audibility + voice.lift < floor || !real && fading {
                    continue;
                }
                // Prefer the attack of tactile one-shots above ambience, even
                // when every lane is occupied. Pinned voices still rank first.
                let tactile = self.most < self.capacity
                    && (u32::from(voice.bus) == KLANG_BUS_FOLEY || voice.sound == Sound::Modal);
                let score = ((voice.score + voice.lift + bonus + 1_000.0) * 1_024.0) as u32;
                score | (u32::from(tactile) << 31)
            };
            best.offer(
                u64::from(score) << 32 | u64::from(!voice.sequence),
                slot as u16,
            );
        }
        for slot in best.slots() {
            if let Some(voice) = self.voices.get_mut(usize::from(slot)) {
                voice.wanted = true;
            }
        }
    }

    /// A quick reversal can give a clip its own lane back before its
    /// eight-millisecond tail ends. Turn that fade around in place so that
    /// a second copy cannot double the peak or crowd out another attack.
    fn realize(&mut self, slot: usize, now: u64) -> bool {
        if let Some(voice) = self.voices.get_mut(slot)
            && voice.sound == Sound::Clip
            && voice.start < now
            && let Some(lane) = self.lanes.iter_mut().find(|lane| {
                lane.owner == Owner::Tail
                    && !lane.hurry
                    && lane.voice.id == voice.id
                    && lane.voice.head == voice.head
            })
        {
            voice.lane = lane.index;
            lane.owner = Owner::Voice;
            lane.fade = lane.fade.map(|f| f.turned(now, self.kit.steal, true));
            self.real += 1;
            return true;
        }
        if let Some(place) = self.free_lane() {
            self.attach(slot, place, now);
            return true;
        }
        false
    }

    /// Hands out lanes according to the last choice.
    fn settle(&mut self, cx: &mut Context<'_>) {
        let now = cx.now;
        self.each(|pool, slot| {
            let Some(voice) = pool.voices.get(slot).copied() else {
                return;
            };
            if voice.phase != Phase::Playing || voice.wanted {
                return;
            }
            // A budget change alone must never cancel an authored cue.
            if voice.has(KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE)
                && (pool.most == pool.capacity || voice.audibility + voice.lift < FLOOR_DB)
            {
                return pool.finish(slot, KLANG_END_INAUDIBLE, now, cx);
            }
            if voice.lane != NO_LANE {
                pool.detach(slot, now);
                pool.stolen += 1;
                cx.outbox
                    .event(voice.event(KLANG_EVENT_VOICE_VIRTUALIZED, now));
            }
        });
        self.stale = false;
        for index in 0..self.count {
            let slot = usize::from(at(&self.live, index));
            let Some(voice) = self.voices.get(slot) else {
                continue;
            };
            if !voice.wanted || voice.lane != NO_LANE || voice.phase != Phase::Playing {
                continue;
            }
            let returns = voice.start < now;
            let event = voice.event(KLANG_EVENT_VOICE_REALIZED, now);
            if self.real < self.most && self.realize(slot, now) {
                if returns {
                    cx.outbox.event(event);
                }
                continue;
            }
            // Every spare lane is a tail. The quietest one hurries, and the voice waits a quantum.
            self.stale = true;
            if let Some(tail) = self.quietest_tail()
                && let Some(lane) = self.lanes.get_mut(tail)
            {
                lane.fade = lane.fade.map(|fade| fade.hurried(now, HURRY));
                lane.hurry = true;
                // The next voice without a lane finds another one.
                lane.peak = f32::INFINITY;
            }
        }
        if let Some(field) = cx.parts.field.get_mut() {
            let voices = self.slots().filter_map(|slot| self.voices.get(slot));
            field.rank(voices.filter_map(|voice| {
                let placement = voice.placement.as_ref()?;
                (voice.lane != NO_LANE).then(|| Ranked {
                    lane: usize::from(voice.lane),
                    voice: voice.id,
                    score: voice.score + voice.lift,
                    mode: placement.mode,
                })
            }));
        }
    }

    // ---- Audio ------------------------------------------------------------------------------

    /// Renders one quantum of all voices into the buses.
    pub fn render(&mut self, cx: &mut Context<'_>) {
        let (now, end) = (cx.now, cx.now + QUANTUM as u64);
        let tick = now.is_multiple_of(TICK);
        for index in 0..self.count {
            let slot = usize::from(at(&self.live, index));
            let Some(voice) = self.voices.get_mut(slot) else {
                continue;
            };
            let starts = voice.phase == Phase::Waiting && voice.start < end;
            if starts {
                voice.phase = Phase::Playing;
                let event = voice.event(KLANG_EVENT_VOICE_STARTED, voice.start);
                cx.outbox.event(event);
                self.stale = true;
            }
            if starts || tick && voice.phase == Phase::Playing {
                self.rate(slot, starts, cx);
            }
        }
        self.weigh(tick || self.stale, cx.parts);
        if tick || self.stale {
            self.select(now);
            self.settle(cx);
        }

        self.each(|pool, slot| pool.run(slot, cx));
        // What has ended may go on as a tail, already in this quantum.
        self.drain(cx);
        for index in 0..self.lanes.len() {
            self.run_tail(index, cx);
        }
        self.drain(cx);
        self.release_streams(cx.assets);
    }

    /// First half of the quantum of a voice: everything up to its filters. The second half follows in
    /// [`Self::drain`], together with that of other voices.
    fn run(&mut self, slot: usize, cx: &mut Context<'_>) {
        let (now, end) = (cx.now, cx.now + QUANTUM as u64);
        let sample_rate = self.kit.sample_rate;
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        if voice.phase != Phase::Playing {
            return;
        }
        let offset = voice.start.saturating_sub(now).min(QUANTUM as u64 - 1) as usize;
        modulate(voice, slot, now, cx.parts);
        voice.glide(sample_rate);

        let mut plan = None;
        if voice.sound == Sound::Stream {
            let Some(source) = cx.assets.streams.get(voice.source) else {
                // Whatever others see has to come in the order of the voices.
                self.drain(cx);
                return self.finish(slot, KLANG_END_SOURCE_DESTROYED, now, cx);
            };
            let next = voice
                .stream
                .plan(source, &voice.head, now, sample_rate as f32);
            if next.ratio != voice.stretch {
                voice.stretch = next.ratio;
                voice.aims[1] = voice.target_step(sample_rate);
            }
            if next.underrun || next.cut {
                let event = voice.event(KLANG_EVENT_PCM_UNDERRUN, now);
                self.drain(cx);
                if next.underrun {
                    self.underruns += 1;
                    cx.outbox.event(event);
                }
                if next.cut {
                    self.fork(slot, now);
                }
            }
            plan = Some(next);
        }
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        if let Some(plan) = plan {
            if let Some(frame) = plan.jump {
                voice.head.position = u64::from(frame) << 32;
            }
            if plan.restart
                && let Some(lane) = self.lanes.get_mut(usize::from(voice.lane))
            {
                lane.resampler.reset();
            }
        }

        let hits = self
            .hits
            .get_mut(slot)
            .filter(|_| voice.sound == Sound::Modal);
        let Some(take) = self.batch.next() else {
            return;
        };
        let real = voice.lane != NO_LANE;
        if let Some(lane) = self.lanes.get_mut(usize::from(voice.lane)) {
            lane.shape = shape_of(cx.parts, slot, voice);
            begin(
                lane,
                voice,
                plan.as_ref(),
                hits,
                offset,
                &mut self.kit,
                cx,
                take,
            );
        } else if let (Some(hits), Some(bank)) = (hits, self.banks.get_mut(slot)) {
            while let Some(hit) = hits
                .iter_mut()
                .filter(|hit| hit.at < end)
                .min_by_key(|h| h.at)
            {
                bank.skip(hit.at.saturating_sub(voice.banked));
                voice.banked = hit.at;
                if let Some(patch) = patch(cx.assets, voice.source) {
                    strike(bank, voice, &patch, hit);
                }
                hit.at = NEVER;
            }
        }
        let ended = self.advance(slot, offset, plan, cx);
        let voice = self.voices.get(slot);
        if !real && ended.is_none() && voice.is_none_or(|voice| !voice.turns(end)) {
            return;
        }
        if let Some(take) = self.batch.next() {
            // Without a lane there is nothing to hear, but the end has to wait for its turn.
            if !real {
                take.mute();
            }
            (take.slot, take.ended) = (Some(slot as u16), ended);
        }
        self.queue(cx);
    }

    /// Moves the playhead of a voice over this quantum. Returns when its sound was over, if it is.
    fn advance(
        &mut self,
        slot: usize,
        offset: usize,
        plan: Option<StreamPlan>,
        cx: &Context<'_>,
    ) -> Option<u64> {
        let (now, end) = (cx.now, cx.now + QUANTUM as u64);
        let voice = self.voices.get_mut(slot)?;
        if voice.sound == Sound::Clip
            && cx
                .assets
                .clips
                .get(voice.source)
                .and_then(|clip| clip.encoded())
                .is_some_and(|data| data.pending())
        {
            return None;
        }
        voice.elapsed.played += (QUANTUM - offset) as u64;
        match voice.sound {
            Sound::Clip => {
                let Some(clip) = cx.assets.clips.get(voice.source) else {
                    return Some(now);
                };
                voice.advance(offset, Some((clip.region.start, clip.region.end)));
                let last = clip.frames << 32;
                (voice.passes == 0 && voice.head.position >= last).then(|| {
                    let past = (voice.head.position - last) / voice.head.step.max(1);
                    end.saturating_sub(past).max(now)
                })
            }
            Sound::Stream => {
                let plan = plan.unwrap_or_default();
                if plan.running {
                    voice.advance(offset, None);
                    voice.stream.bound(&mut voice.head);
                }
                plan.finished.then_some(end)
            }
            Sound::Modal => {
                let hits = self.hits.get(slot);
                let waiting = hits.is_some_and(|hits| hits.iter().any(|hit| hit.at != NEVER));
                (!waiting && voice.ends <= end).then_some(end)
            }
            Sound::Continuous => {
                let lane = self.lanes.get(usize::from(voice.lane));
                let over = match lane.map(|lane| &lane.synth) {
                    Some(Synth::Continuous(synth)) => synth.finished,
                    // Nobody hears it, so the clock has to tell.
                    _ => {
                        let age = voice.elapsed.played as f32 / self.kit.sample_rate as f32;
                        Continuous::duration(&voice.params).is_some_and(|length| age >= length)
                    }
                };
                over.then_some(end)
            }
        }
    }

    /// First half of the quantum of a lane that fades out on its own.
    fn run_tail(&mut self, index: usize, cx: &mut Context<'_>) {
        let Some(lane) = self.lanes.get_mut(index) else {
            return;
        };
        if !matches!(lane.owner, Owner::Tail | Owner::Echo) {
            return;
        }
        let Some(take) = self.batch.next() else {
            return;
        };
        let mut voice = lane.voice;
        voice.glide(self.kit.sample_rate);
        begin(lane, &mut voice, None, None, 0, &mut self.kit, cx, take);
        if lane.owner == Owner::Tail {
            let region = loop_of(&voice, cx.assets);
            voice.advance(0, region);
            if voice.sound == Sound::Stream {
                voice.stream.bound(&mut voice.head);
            }
        }
        lane.voice = voice;
        self.queue(cx);
    }

    /// Puts the next take in the queue, and empties it once there is enough work.
    fn queue(&mut self, cx: &mut Context<'_>) {
        self.batch.push();
        if self.batch.is_full() {
            self.drain(cx);
        }
    }

    /// Second half of the quantum for all voices and tails that wait.
    fn drain(&mut self, cx: &mut Context<'_>) {
        if self.batch.takes().is_empty() {
            return;
        }
        let kernels = cx.parts.kernels;
        self.batch.filter(&kernels, &mut self.lanes);
        cx.parts.lap(Stage::Filters);
        let end = cx.now + QUANTUM as u64;
        for index in 0..self.batch.takes().len() {
            let Some(take) = self.batch.takes().get_mut(index) else {
                break;
            };
            let lane = self.lanes.get_mut(usize::from(take.lane));
            if let Some(slot) = take.slot.map(usize::from) {
                if let (Some(lane), Some(voice)) = (lane, self.voices.get_mut(slot)) {
                    deliver(lane, voice, take, cx);
                }
                let ended = take.ended;
                self.close(slot, ended, cx);
            } else if let Some(lane) = lane {
                let mut voice = lane.voice;
                deliver(lane, &mut voice, take, cx);
                lane.voice = voice;
                if lane.owner == Owner::Echo || lane.fade.is_none_or(|fade| fade.done(end)) {
                    lane.fall_silent();
                }
            }
        }
        self.batch.clear();
    }

    /// Ends or pauses a voice whose sound or fade is over with this quantum.
    fn close(&mut self, slot: usize, ended: Option<u64>, cx: &mut Context<'_>) {
        let end = cx.now + QUANTUM as u64;
        let Some(voice) = self.voices.get_mut(slot) else {
            return;
        };
        if let Some(time) = ended {
            let index = usize::from(voice.lane);
            let quiet = self.lanes.get(index).is_some_and(|lane| !lane.rings());
            self.finish(slot, KLANG_END_FINISHED, time, cx);
            if quiet && let Some(lane) = self.lanes.get_mut(index) {
                lane.owner = Owner::Free;
            }
            return;
        }
        if let Some(stop) = voice.stop
            && stop.done(end)
        {
            let time = (stop.start.max(0) as u64 + stop.frames as u64).min(end);
            let reason = voice.reason;
            return self.end_silent(slot, reason, time, cx);
        }
        if voice.edge.is_some_and(|edge| edge.done(end)) {
            if voice.pausing {
                voice.phase = Phase::Paused;
                voice.paused = end;
                voice.pausing = false;
                self.drop_lane(slot, end);
                self.stale = true;
            } else {
                voice.edge = None;
            }
        }
    }

    /// Gives back the lane of a voice that has faded to silence.
    fn drop_lane(&mut self, slot: usize, now: u64) {
        let index = self.voices.get(slot).map_or(NO_LANE, |voice| voice.lane);
        self.detach(slot, now);
        if let Some(lane) = self.lanes.get_mut(usize::from(index))
            && lane.owner == Owner::Tail
        {
            lane.fall_silent();
        }
    }

    fn end_silent(&mut self, slot: usize, reason: u32, time: u64, cx: &mut Context<'_>) {
        self.drop_lane(slot, time);
        self.finish(slot, reason, time, cx);
    }

    /// Returns ring space that neither a voice nor a tail will read again.
    fn release_streams(&mut self, assets: &Assets) {
        for index in 0..self.count {
            let Some(voice) = self.voices.get(usize::from(at(&self.live, index))) else {
                continue;
            };
            if voice.sound != Sound::Stream {
                continue;
            }
            let Some(source) = assets.streams.get(voice.source) else {
                continue;
            };
            // The interpolator and the half-band look back a little.
            let keep = |voice: &Voice| {
                let back = crate::stream::history_frames(voice.head.step);
                voice.head.frame().wrapping_sub(back)
            };
            let oldest = self
                .lanes
                .iter()
                .filter(|lane| lane.owner == Owner::Tail && lane.voice.source == voice.source)
                .filter(|lane| lane.voice.sound == Sound::Stream)
                .fold(keep(voice), |oldest, lane| {
                    crate::stream::earlier(oldest, keep(&lane.voice))
                });
            source.release(oldest, voice.stream.end);
        }
    }

    // ---- Reports ----------------------------------------------------------------------------

    /// Shows the control thread where every voice is.
    pub fn publish(&self) {
        for slot in self.slots() {
            let (Some(voice), Some(status)) = (self.voices.get(slot), self.board.get(slot)) else {
                continue;
            };
            let state = match voice.phase {
                Phase::Free => KLANG_VOICE_STATE_ENDED,
                Phase::Waiting => KLANG_VOICE_STATE_PENDING,
                Phase::Paused => KLANG_VOICE_STATE_PAUSED,
                Phase::Playing if voice.lane != NO_LANE => KLANG_VOICE_STATE_REAL,
                Phase::Playing => KLANG_VOICE_STATE_VIRTUAL,
            };
            let heard = voice.level * voice.gain.value;
            status.state.store(state, Ordering::Relaxed);
            status
                .playhead
                .store(voice.head.position, Ordering::Relaxed);
            status
                .audibility
                .store(voice.audibility.to_bits(), Ordering::Relaxed);
            status.rms.store(heard.to_bits(), Ordering::Relaxed);
            let score = voice.score + voice.lift;
            status.score.store(score.to_bits(), Ordering::Relaxed);
            status
                .generation
                .store(voice.generation(), Ordering::Release);
        }
    }

    /// Sends the envelope of every voice that asked for one.
    pub fn report_envelopes(&mut self, now: u64, outbox: &mut Outbox) {
        for index in 0..self.count {
            let slot = usize::from(at(&self.live, index));
            let Some(voice) = self.voices.get_mut(slot) else {
                continue;
            };
            if !voice.has(KLANG_VOICE_FLAG_EMIT_ENVELOPE) {
                continue;
            }
            let meter = core::mem::take(&mut voice.meter);
            let rms = (meter.energy / f64::from(meter.frames.max(1))).sqrt() as f32;
            let speaking = match voice.sound {
                Sound::Stream => voice.stream.speaking(),
                Sound::Continuous => voice.pitch_hz > 0.0,
                _ => rms > 0.008, // -42 dBFS, like the voice gate
            };
            outbox.envelope(KlangVoiceEnvelope {
                voice: voice.id,
                sample_time: now,
                user_data: voice.user_data,
                rms,
                peak: meter.peak,
                pitch_hz: voice.pitch_hz,
                pitch_confidence: f32::from(voice.pitch_hz > 0.0),
                speaking: u32::from(speaking),
                reserved: 0,
            });
        }
    }
}

/// What the routes of its instance made of a voice in this quantum.
#[inline]
fn modulation_of(parts: &Parts, slot: usize, voice: &Voice) -> VoiceMod {
    match parts.modulation.get() {
        Some(modulation) if voice.member != 0 => modulation.of(slot),
        _ => VoiceMod::NEUTRAL,
    }
}

/// Runs the routes of a voice for this quantum and passes the pitch on to its playhead.
#[inline]
fn modulate(voice: &mut Voice, slot: usize, now: u64, parts: &mut Parts) {
    if voice.member == 0 {
        return;
    }
    let Some(modulation) = parts.modulation.get_mut() else {
        return;
    };
    modulation.evaluate(
        slot,
        voice.member,
        &Heard {
            placement: voice.placement.as_ref(),
            age: voice.elapsed.played,
            starts: voice.elapsed.played == 0,
            real: voice.lane != NO_LANE,
            stopping: voice.stop.is_some_and(|stop| stop.start <= now as i64),
        },
    );
    let bend = limit((modulation.of(slot).pitch / 12.0).exp2(), 0.125, 8.0);
    if bend != voice.bend {
        voice.bend = bend;
        voice.moving = true;
    }
}

/// Modulation and HDR as factors for the lane of a voice.
#[inline]
fn shape_of(parts: &Parts, slot: usize, voice: &Voice) -> Shape {
    let covered = parts.hdr.covers(usize::from(voice.bus));
    if voice.member == 0 && !covered {
        return Shape::NEUTRAL;
    }
    let own = modulation_of(parts, slot, voice);
    let (gain_db, knee) = if covered {
        parts.hdr.gain(own.hdr_db, voice.audibility + own.hdr_db)
    } else {
        (0.0, 1.0)
    };
    let [reverb, delay] = own.sends.map(db_to_gain);
    Shape {
        gain: db_to_gain(own.gain_db + gain_db) * knee * own.weight,
        lowpass: own.lowpass,
        highpass: own.highpass,
        pan: own.pan,
        width: own.width,
        reverb,
        delay,
        audio_rate: own.audio_rate,
    }
}

fn log2_ratio(ratio: f32) -> f32 {
    ratio.max(0.01).log2()
}

fn loop_of(voice: &Voice, assets: &Assets) -> Option<(u32, u32)> {
    let clip = assets.clips.get(voice.source)?;
    (voice.sound == Sound::Clip).then_some((clip.region.start, clip.region.end))
}

/// Bounded min-heap of the highest keys.
struct Best {
    items: [(u64, u16); REAL],
    count: usize,
    most: usize,
}

impl Best {
    fn new(most: usize) -> Self {
        Self {
            items: [(0, 0); REAL],
            count: 0,
            most: most.min(REAL),
        }
    }

    fn key(&self, index: usize) -> u64 {
        self.items.get(index).map_or(u64::MAX, |item| item.0)
    }

    fn slots(&self) -> impl Iterator<Item = u16> + '_ {
        self.items.iter().take(self.count).map(|item| item.1)
    }

    fn offer(&mut self, key: u64, slot: u16) {
        const MASK: usize = REAL - 1;
        if self.count < self.most {
            let mut index = self.count;
            self.count += 1;
            while index > 0 {
                let parent = (index - 1) / 2;
                if self.key(parent) <= key {
                    break;
                }
                self.items[index & MASK] = self.items[parent & MASK];
                index = parent;
            }
            self.items[index & MASK] = (key, slot);
            return;
        }
        if self.count == 0 || key <= self.key(0) {
            return;
        }
        let mut index = 0;
        loop {
            let mut child = 2 * index + 1;
            if child >= self.count {
                break;
            }
            if child + 1 < self.count && self.key(child + 1) < self.key(child) {
                child += 1;
            }
            if self.key(child) >= key {
                break;
            }
            self.items[index & MASK] = self.items[child & MASK];
            index = child;
        }
        self.items[index & MASK] = (key, slot);
    }
}

#[cfg(test)]
mod tests {
    use crate::abi::*;
    use crate::defaults;
    use crate::engine_tests::{Rig, command, noise, order, same};
    use crate::rt::Rng;
    use alloc::vec::Vec;

    fn submit(rig: &mut Rig, command: KlangVoiceCommand) -> u64 {
        let mut commands = [command];
        assert_eq!(rig.control.submit(&mut commands), (1, KlangStatus::Ok));
        commands[0].voice
    }

    /// A voice with a swept low-pass that starts, fades, pauses and stops, among `crowd` silent voices
    /// that come and go. They use the same groups, but nobody hears them.
    fn in_a_crowd(crowd: usize, channels: u32) -> Rig {
        let mut rig = Rig::with(|config| config.max_real_voices = 128);
        let sound = noise(5, 0.4, 48_000);
        let clip = rig.clip_with(&sound, channels, |_| {});
        let nothing = [
            rig.clip_with(&[0.0; 9_600], 1, |_| {}),
            rig.clip_with(&[0.0; 9_600], 2, |_| {}),
        ];
        let mut rng = Rng::new(17);
        let mut silent = |rig: &mut Rig| {
            let random = rng.next_u32();
            submit(
                rig,
                KlangVoiceCommand {
                    // Else silence would be virtual and in no group at all.
                    flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                    loop_count: -1,
                    lowpass_hz: if random & 1 == 0 { 20_000.0 } else { 3_000.0 },
                    highpass_hz: if random & 6 == 0 { 10.0 } else { 200.0 },
                    ..command(nothing[random as usize / 8 % 2])
                },
            )
        };
        let mut others: Vec<u64> = (0..crowd / 2).map(|_| silent(&mut rig)).collect();
        let voice = submit(
            &mut rig,
            KlangVoiceCommand {
                loop_count: -1,
                pitch: 0.83,
                lowpass_hz: 900.0,
                fade_in_ms: 40.0,
                ..command(clip)
            },
        );
        for step in 0..60 {
            if crowd > 0 {
                let other = silent(&mut rig);
                others.push(other);
                if others.len() > crowd {
                    let gone = others.remove(step * 7 % crowd);
                    let stop = KlangVoiceCommand {
                        fade_out_ms: (step % 5) as f32 * 4.0,
                        ..order(KLANG_VOICE_CMD_STOP, gone)
                    };
                    submit(&mut rig, stop);
                }
            }
            let sweep = |mask, hz| KlangVoiceCommand {
                param_mask: mask,
                lowpass_hz: hz,
                highpass_hz: hz,
                ramp_ms: 25.0,
                ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
            };
            match step {
                8 => submit(&mut rig, sweep(KLANG_VOICE_PARAM_LOWPASS, 7_000.0)),
                16 => submit(&mut rig, sweep(KLANG_VOICE_PARAM_HIGHPASS, 400.0)),
                24 => submit(&mut rig, sweep(KLANG_VOICE_PARAM_LOWPASS, 20_000.0)),
                32 => submit(&mut rig, order(KLANG_VOICE_CMD_PAUSE, voice)),
                36 => submit(&mut rig, order(KLANG_VOICE_CMD_RESUME, voice)),
                44 => submit(&mut rig, sweep(KLANG_VOICE_PARAM_HIGHPASS, 10.0)),
                50 => submit(
                    &mut rig,
                    KlangVoiceCommand {
                        fade_out_ms: 30.0,
                        ..order(KLANG_VOICE_CMD_STOP, voice)
                    },
                ),
                _ => 0,
            };
            rig.render(256);
            let real = rig.control.telemetry().real_voices as usize;
            assert!(real >= others.len(), "{real} real in step {step}");
        }
        rig
    }

    /// Alone it takes the scalar path, in the crowd another lane of another group all the time.
    #[test]
    fn a_voice_that_changes_groups_in_the_middle_of_a_fade_sounds_the_same() {
        for channels in [1, 2] {
            let alone = in_a_crowd(0, channels);
            assert!(alone.left.iter().any(|x| x.abs() > 0.05));
            for crowd in [1, 7, 8, 40] {
                let among = in_a_crowd(crowd, channels);
                same(&among.left, &alone.left);
                same(&among.right, &alone.right);
            }
        }
    }

    /// Voices wait for each other's filters. Nobody may notice from the order of the reports.
    #[test]
    fn voices_that_end_together_report_in_the_order_of_the_house() {
        let mut rig = Rig::new();
        let clips = [1, 2].map(|channels| {
            let pcm = noise(3, 0.1, 1_000 * channels as usize);
            rig.clip_with(&pcm, channels, |_| {})
        });
        let voices: Vec<u64> = (0..60)
            .map(|index: usize| {
                let start = KlangVoiceCommand {
                    // Some are too quiet to be real, and some have no filter.
                    gain: if index % 7 == 3 { 0.0 } else { 0.1 },
                    lowpass_hz: if index.is_multiple_of(3) {
                        20_000.0
                    } else {
                        2_000.0
                    },
                    highpass_hz: if index.is_multiple_of(5) { 100.0 } else { 10.0 },
                    ..command(clips[index % 4 / 3])
                };
                submit(&mut rig, start)
            })
            .collect();
        rig.render(2_048);
        let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
        // The house is walked from the last voice to the first.
        let order: Vec<u64> = ended.iter().rev().map(|event| event.voice).collect();
        assert_eq!(order, voices);
    }

    #[test]
    fn the_whole_house_can_be_real() {
        let mut rig = Rig::with(|config| {
            config.max_real_voices = KLANG_MAX_REAL_VOICES_1_1;
            config.max_virtual_voices = 300;
        });
        let clip = rig.clip(&noise(9, 0.5, 48_000));
        for index in 0..300 {
            let start = KlangVoiceCommand {
                loop_count: -1,
                gain: 0.02,
                lowpass_hz: 500.0 + 50.0 * index as f32,
                ..defaults::voice_command()
            };
            let source = clip;
            submit(&mut rig, KlangVoiceCommand { source, ..start });
        }
        rig.render(9_600);
        let telemetry = rig.control.telemetry();
        assert_eq!((telemetry.real_voices, telemetry.virtual_voices), (256, 44));
        assert_eq!(telemetry.sanitized_samples, 0);
        assert!(rig.left.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }
}
