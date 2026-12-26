//! The scenes that the gates and the listening renders share. Everything in them is a function of the
//! seed and the frame count, so two runs with the same steps make the same audio.

use crate::engine::{Engine, Outcome, clip_desc, order, param, play, track_desc};
use crate::{BlockTimes, processor};
use klang_core::abi::*;
use klang_core::defaults;
use klang_core::rt::Rng;
use std::f32::consts::TAU;
use std::time::Instant;

/// Frames between two game frames: three callbacks of 256, about 62 per second.
pub const FRAME: usize = 768;

/// How long callbacks took: by the clock, which is what counts, and on the processor, which leaves
/// out the time other programs took from them. The second is `None` where the system does not tell.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub clock: BlockTimes,
    pub processor: Option<BlockTimes>,
}

/// Renders `blocks` callbacks of 256 frames with a game frame before every third, and times the
/// callbacks alone.
pub fn timed(scene: &mut Scene, blocks: usize) -> Outcome<Timing> {
    let mut block = [0f32; 512];
    let [mut clock, mut busy] = [const { Vec::new() }; 2];
    for callback in 0..blocks {
        if callback % 3 == 0 {
            scene.step(FRAME)?;
        }
        let before = processor::time();
        let start = Instant::now();
        scene.engine.render(&mut block)?;
        clock.push(start.elapsed().as_secs_f64() * 1e6);
        let after = processor::time();
        busy.extend(after.zip(before).map(|(after, before)| after - before));
    }
    Ok(Timing {
        clock: BlockTimes::of(clock),
        processor: (!busy.is_empty()).then(|| BlockTimes::of(busy)),
    })
}

/// What a scene consists of.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Voices alive at any time, and how many of them sound.
    pub voices: usize,
    pub real: u32,
    /// Adds every effect, synth voices, streams, music, snapshots and constant change.
    pub everything: bool,
    /// Gain of one looping voice.
    pub gain: f32,
    /// How many of the looping voices, the nearest first, hear the walls of a room.
    pub reflections: usize,
    /// Sound field of order 2 with eight voices left out of it, if this build has one. Without it
    /// every voice keeps its own HRTF, which costs more.
    pub soundfield: bool,
}

impl Options {
    /// The scene of the speed gate: 512 looping HRTF voices of which 64 sound, eight buses with an
    /// EQ each, one reverb and the master stage.
    pub const SPEED: Self = Self {
        voices: 512,
        real: 64,
        everything: false,
        gain: 0.25,
        reflections: 0,
        soundfield: false,
    };
    /// The scene of gate N9.3: twice as many voices sound, and 64 of them have reflections.
    pub const CROWD: Self = Self {
        real: 128,
        reflections: 64,
        soundfield: true,
        ..Self::SPEED
    };
    pub const EVERYTHING: Self = Self {
        everything: true,
        ..Self::SPEED
    };
}

/// A looping voice that circles the listener.
#[derive(Clone, Copy, Debug)]
struct Emitter {
    angle: f32,
    radius: f32,
    height: f32,
    /// Radians per second.
    speed: f32,
}

impl Emitter {
    fn spatial(&self) -> KlangSpatialParams {
        let (sin, cos) = self.angle.sin_cos();
        let along = self.speed * self.radius;
        KlangSpatialParams {
            position: [self.radius * sin, self.height, self.radius * cos],
            velocity: [along * cos, 0.0, -along * sin],
            max_distance_m: 60.0,
            ..defaults::spatial()
        }
    }
}

/// The parts of a scene with everything in it.
#[derive(Debug)]
struct Extras {
    bang: KlangClipId,
    patch: KlangSynthId,
    ringing: [KlangVoiceId; 8],
    flowing: [KlangVoiceId; 6],
    /// Stream, channels, phase of its tone.
    streams: [(KlangPcmStreamId, u32, f32); 4],
    feed: Vec<f32>,
    tracks: [KlangMusicTrackId; 2],
}

/// An engine with work to do.
#[derive(Debug)]
pub struct Scene {
    pub engine: Engine,
    options: Options,
    rng: Rng,
    clips: [KlangClipId; 4],
    emitters: Vec<Emitter>,
    voices: Vec<KlangVoiceId>,
    positions: Vec<KlangSpatialParams>,
    extras: Option<Extras>,
    steps: u32,
    events: Vec<KlangEvent>,
    /// Looping voices with walls around them.
    walled: Vec<usize>,
    /// The voices share a sound field.
    pub soundfield: bool,
    /// Events seen of each kind.
    pub seen: [u32; 16],
}

/// Value of a parameter that sweeps between two limits, `period` steps for a round trip.
fn sweep(step: u32, period: u32, low: f32, high: f32) -> f32 {
    let phase = (step % period) as f32 / period as f32;
    low + (high - low) * (0.5 - 0.5 * (TAU * phase).cos())
}

/// One second of a looping sound with a few partials and some noise.
fn texture(rng: &mut Rng, hz: f32) -> Vec<f32> {
    (0..48_000)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let tone: f32 = (1..=5)
                .map(|k| (TAU * (hz * k as f32).round() * t).sin() / k as f32)
                .sum();
            0.3 * tone + 0.15 * rng.bipolar()
        })
        .collect()
}

/// A decaying hit.
fn hit(rng: &mut Rng, hz: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let fade = (-6.9 * i as f32 / frames as f32).exp();
            (0.6 * (TAU * hz * t).sin() + 0.4 * rng.bipolar()) * fade
        })
        .collect()
}

pub fn strike(rng: &mut Rng) -> KlangModalTrigger {
    let mut unit = || 0.5 + 0.5 * rng.bipolar();
    KlangModalTrigger {
        striker_material: KLANG_MATERIAL_WOOD_HARD,
        target_material: (15.99 * unit()) as u32,
        velocity_mps: 1.0 + 5.0 * unit(),
        mass_kg: 0.2 + unit(),
        hardness: unit(),
        strike_position: unit(),
        size_scale: 0.5 + unit(),
        damping_scale: 0.5 + unit(),
        brightness: 0.5 + unit(),
        wetness: 0.5 * unit(),
        gain: 0.5,
        seed: (1e6 * unit()) as u32,
        ..Default::default()
    }
}

impl Scene {
    pub fn new(options: Options) -> Outcome<Self> {
        let engine = Engine::new(|config| {
            config.max_real_voices = options.real;
            config.max_virtual_voices = options.voices.max(options.real as usize) as u32;
        })?;
        let soundfield = options.soundfield
            && engine.info()?.capabilities & u64::from(KLANG_CAP_SOUNDFIELD) != 0
            && engine.set_soundfield(2, 8, options.reflections as u32)?;
        let mut rng = Rng::new(0x5EED);
        // Mono and stereo, 32 and 16 bit, with and without the high-quality copies.
        let long = clip_desc(1, 0);
        let hq = KlangClipDesc {
            flags: KLANG_CLIP_FLAG_HQ_2X,
            ..long
        };
        let stereo = KlangClipDesc {
            channels: 2,
            flags: KLANG_CLIP_FLAG_HQ_2X | KLANG_CLIP_FLAG_PITCH_MIPS,
            ..long
        };
        let short = |x: &f32| (32_767.0 * x.clamp(-1.0, 1.0)) as i16;
        let sixteen: Vec<i16> = texture(&mut rng, 330.0).iter().map(short).collect();
        let clips = [
            engine.clip(hq, &texture(&mut rng, 110.0))?,
            engine.clip(hq, &texture(&mut rng, 220.0))?,
            engine.clip_i16(long, &sixteen)?,
            if options.everything {
                let pair = [texture(&mut rng, 165.0), texture(&mut rng, 165.0)];
                let frames = pair[0].iter().zip(&pair[1]);
                engine.clip(
                    stereo,
                    &frames.flat_map(|(l, r)| [*l, *r]).collect::<Vec<_>>(),
                )?
            } else {
                engine.clip(hq, &texture(&mut rng, 165.0))?
            },
        ];

        for bus in 0..8 {
            engine.rack(bus, 0, KLANG_DSP_EQ4, |eq| {
                for (gain, db) in [(1, 2.0), (5, -3.0), (9, 1.5), (13, -2.0)] {
                    eq.p[gain] = db;
                }
            })?;
        }
        engine.rack(KLANG_BUS_REVERB_SEND, 1, KLANG_DSP_REVERB, |reverb| {
            reverb.p[KLANG_REVERB_P_RT60_S as usize] = 2.0;
        })?;

        let mut scene = Self {
            engine,
            options,
            rng,
            clips,
            emitters: Vec::with_capacity(options.voices),
            voices: Vec::with_capacity(options.voices),
            positions: Vec::with_capacity(options.voices),
            extras: None,
            steps: 0,
            events: vec![KlangEvent::default(); 256],
            walled: Vec::new(),
            soundfield,
            seen: [0; 16],
        };
        let taken = if options.everything {
            scene.extras = Some(scene.furnish()?);
            // Room for the synth voices, the streams and the one-shots.
            8 + 6 + 4 + 16
        } else {
            0
        };
        for index in 0..options.voices.saturating_sub(taken) {
            let emitter = Emitter {
                angle: TAU * scene.unit(),
                radius: 1.5 + 40.0 * scene.unit(),
                height: 4.0 * scene.rng.bipolar(),
                speed: 0.6 * scene.rng.bipolar(),
            };
            scene.emitters.push(emitter);
            scene.positions.push(emitter.spatial());
            let voice = scene.start(index)?;
            scene.voices.push(voice);
        }
        let distance = |index: &usize| {
            let emitter = &scene.emitters[*index];
            emitter.radius.hypot(emitter.height)
        };
        let mut nearest: Vec<usize> = (0..scene.voices.len()).collect();
        nearest.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        nearest.truncate(options.reflections);
        for index in &nearest {
            let walls = room(*index as u32);
            scene.engine.set_acoustics(scene.voices[*index], &walls)?;
        }
        scene.walled = nearest;
        Ok(scene)
    }

    fn unit(&mut self) -> f32 {
        0.5 + 0.5 * self.rng.bipolar()
    }

    /// Starts the looping voice of emitter `index`.
    fn start(&mut self, index: usize) -> Outcome<KlangVoiceId> {
        let clip = self.clips[index % self.clips.len()];
        let command = KlangVoiceCommand {
            flags: KLANG_VOICE_FLAG_SPATIAL,
            bus: 1 + index as u32 % 5,
            loop_count: -1,
            source_offset_frames: (40_000.0 * self.unit()) as u64,
            gain: self.options.gain,
            // Never 1, which would skip the interpolation.
            pitch: 0.63 + 0.61 * self.unit(),
            lowpass_hz: 4_000.0 + 12_000.0 * self.unit(),
            highpass_hz: 60.0,
            reverb_send: 0.2,
            fade_in_ms: 5.0,
            ..play(KLANG_SOURCE_CLIP, clip)
        };
        self.engine.play(&command, self.positions.get(index))
    }

    /// Every effect, synth voices, streams, music and snapshots.
    fn furnish(&mut self) -> Outcome<Extras> {
        let engine = &self.engine;
        let rng = &mut self.rng;
        engine.set_parent(8, KLANG_BUS_VOICE)?;
        engine.set_parent(9, KLANG_BUS_AMBIENCE)?;
        engine.rack(KLANG_BUS_SFX, 1, KLANG_DSP_COMPRESSOR, |_| {})?;
        engine.rack(KLANG_BUS_FOLEY, 1, KLANG_DSP_SATURATOR, |_| {})?;
        engine.rack(KLANG_BUS_VOICE, 1, KLANG_DSP_GATE, |_| {})?;
        engine.rack(KLANG_BUS_MUSIC, 1, KLANG_DSP_DUCKER, |ducker| {
            ducker.key_bus = KLANG_BUS_VOICE;
        })?;
        engine.rack(KLANG_BUS_DELAY_SEND, 1, KLANG_DSP_DELAY, |delay| {
            delay.mode = KLANG_DELAY_MODE_TAPE;
            delay.p[KLANG_DELAY_P_WOW_DEPTH_MS as usize] = 1.0;
        })?;
        engine.rack(8, 0, KLANG_DSP_RADIO, |_| {})?;
        engine.rack(9, 0, KLANG_DSP_CHORUS, |_| {})?;
        engine.set_send(KLANG_BUS_FOLEY, KLANG_BUS_REVERB_SEND, 0.3)?;
        engine.set_send(KLANG_BUS_MUSIC, KLANG_BUS_DELAY_SEND, 0.2)?;
        engine.define_snapshot(
            0,
            &[
                KlangParamValue {
                    param: param(KLANG_TARGET_BUS, KLANG_BUS_SFX, 0, KLANG_BUS_P_GAIN),
                    value: 0.4,
                },
                KlangParamValue {
                    param: param(KLANG_TARGET_DSP, KLANG_BUS_MUSIC, 0, 13),
                    value: -18.0,
                },
            ],
        )?;
        engine.define_snapshot(
            1,
            &[KlangParamValue {
                param: param(
                    KLANG_TARGET_DSP,
                    KLANG_BUS_REVERB_SEND,
                    1,
                    KLANG_REVERB_P_RT60_S,
                ),
                value: 6.0,
            }],
        )?;

        let bang = engine.clip(clip_desc(1, 0), &hit(rng, 90.0, 9_600))?;
        let mut patch = KlangSynthPatchDesc {
            struct_size: size_of::<KlangSynthPatchDesc>() as u32,
            mode_count: 12,
            base_material: KLANG_MATERIAL_CERAMIC_GLASS,
            contact_ms: 0.8,
            noise_gain: 0.2,
            reference_mass_kg: 1.0,
            body_gain: 0.5,
            ..Default::default()
        };
        for mode in 0..12 {
            let k = mode as f32 + 1.0;
            patch.freq_hz[mode] = 310.0 * k.powf(1.3);
            patch.gain[mode] = 1.0 / k;
            patch.t60_s[mode] = 1.5 / k.sqrt();
        }
        let patch = engine.patch(&patch)?;

        // Four stems of eight beats at 120 bpm, and a second track in another tempo.
        let mut stems = |beat: usize| -> Outcome<[u64; 4]> {
            let mut clips = [0; 4];
            for (index, clip) in clips.iter_mut().enumerate() {
                let mut pcm = vec![0.0; 8 * beat];
                for start in 0..8 {
                    let note = hit(rng, 80.0 * (index + 1) as f32, beat);
                    for (x, y) in pcm.iter_mut().skip(start * beat).zip(note) {
                        *x += 0.2 * y;
                    }
                }
                *clip = engine.clip(clip_desc(1, 0), &pcm)?;
            }
            Ok(clips)
        };
        let (slow, fast) = (stems(24_000)?, stems(20_000)?);
        let marker = [KlangMusicMarker {
            frame: 30_000,
            marker_id: 1,
            flags: 0,
        }];
        let looped = |clips: &[u64], bpm: f64, end: u64| KlangMusicTrackDesc {
            loop_end_frame: end,
            ..track_desc(clips, bpm)
        };
        let tracks = [
            engine.track(&looped(&slow, 120.0, 8 * 24_000), &marker)?,
            engine.track(&looped(&fast, 144.0, 8 * 20_000), &marker)?,
        ];
        engine.transition(&KlangMusicTransition {
            track: tracks[0],
            fade_in_ms: 20.0,
            ..Default::default()
        })?;

        let mut ringing = [0; 8];
        for (index, voice) in ringing.iter_mut().enumerate() {
            let command = KlangVoiceCommand {
                bus: KLANG_BUS_FOLEY,
                priority: 200,
                reverb_send: 0.3,
                delay_send: 0.2,
                ..play(KLANG_SOURCE_MODAL, if index < 4 { patch } else { 0 })
            };
            *voice = engine.play_modal(&command, None, &strike(rng))?;
        }
        let mut flowing = [0; 6];
        for (model, voice) in (0..).zip(&mut flowing) {
            let command = KlangVoiceCommand {
                bus: 9,
                priority: 200,
                gain: 0.5,
                ..play(KLANG_SOURCE_CONTINUOUS, 0)
            };
            *voice = engine.play_continuous(&command, None, &flow(model, 0))?;
        }
        let mut streams = [(0, 1, 0.0); 4];
        for (index, (stream, channels, _)) in streams.iter_mut().enumerate() {
            let chat = index % 2 == 0;
            *channels = if chat { 1 } else { 2 };
            let flags = if chat { KLANG_PCM_FLAG_VOICE_CHAT } else { 0 };
            *stream = engine.stream(*channels, flags)?;
            let command = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_EMIT_ENVELOPE
                    | KLANG_VOICE_FLAG_NEVER_VIRTUAL
                    | if chat { KLANG_VOICE_FLAG_SPATIAL } else { 0 },
                bus: if chat { 8 } else { KLANG_BUS_VOICE },
                gain: 0.5,
                ..play(KLANG_SOURCE_PCM_STREAM, *stream)
            };
            engine.play(&command, chat.then_some(&defaults::spatial()))?;
        }
        Ok(Extras {
            bang,
            patch,
            ringing,
            flowing,
            streams,
            feed: vec![0.0; 2 * 8_192],
            tracks,
        })
    }

    /// The work of one game frame before the next `frames` are rendered. Makes no heap operation.
    pub fn step(&mut self, frames: usize) -> Outcome {
        let seconds = frames as f32 / 48_000.0;
        for (emitter, params) in self.emitters.iter_mut().zip(&mut self.positions) {
            emitter.angle = (emitter.angle + emitter.speed * seconds) % TAU;
            *params = emitter.spatial();
        }
        self.engine.set_spatial(&self.voices, &self.positions)?;
        let yaw = sweep(self.steps, 400, -0.8, 0.8);
        self.engine.set_listener(&KlangListenerParams {
            forward: [yaw.sin(), 0.0, yaw.cos()],
            up: [0.0, 1.0, 0.0],
            head_radius_m: 0.0875,
            ..Default::default()
        })?;
        // Probes report a few rooms in every game frame.
        for turn in 0..self.walled.len().min(4) {
            let index = self.walled[(4 * self.steps as usize + turn) % self.walled.len()];
            let walls = room(self.steps + index as u32);
            self.engine.set_acoustics(self.voices[index], &walls)?;
        }
        if self.options.everything {
            self.churn(frames)?;
        }
        self.engine.update()?;
        loop {
            let events = self.engine.poll(&mut self.events)?;
            for event in events {
                if let Some(count) = self.seen.get_mut(event.kind as usize) {
                    *count += 1;
                }
            }
            if events.is_empty() {
                break;
            }
        }
        self.steps += 1;
        Ok(())
    }

    /// Starts, stops, steals, strikes, automates and feeds.
    fn churn(&mut self, frames: usize) -> Outcome {
        let step = self.steps;
        let count = self.voices.len();
        let pick = |rng: &mut Rng| rng.next_u32() as usize % count.max(1);

        // Replaces two looping voices, and disturbs a few more.
        for _ in 0..2 {
            let index = pick(&mut self.rng);
            let voice = self.voices[index];
            let stop = KlangVoiceCommand {
                fade_out_ms: 8.0,
                ..order(KLANG_VOICE_CMD_STOP, voice)
            };
            self.engine.submit(&mut [stop]);
            // The house may be full until the old voice has faded. Then it is tried again later.
            if let Ok(voice) = self.start(index) {
                self.voices[index] = voice;
            }
        }
        let any = pick(&mut self.rng);
        let mut batch = [
            KlangVoiceCommand {
                param_mask: KLANG_VOICE_PARAM_PITCH | KLANG_VOICE_PARAM_LOWPASS,
                pitch: 0.6 + self.unit(),
                lowpass_hz: 500.0 + 15_000.0 * self.unit(),
                ..order(KLANG_VOICE_CMD_SET_PARAMS, self.voices[any])
            },
            KlangVoiceCommand {
                source_offset_frames: (40_000.0 * self.unit()) as u64,
                ..order(KLANG_VOICE_CMD_SEEK, self.voices[(any + 1) % count])
            },
            order(KLANG_VOICE_CMD_PAUSE, self.voices[step as usize % 16]),
            order(
                KLANG_VOICE_CMD_RESUME,
                self.voices[(step as usize + 8) % 16],
            ),
        ];
        for command in &mut batch {
            self.engine.submit(core::slice::from_mut(command));
        }

        let Some(extras) = &mut self.extras else {
            return Ok(());
        };
        let (engine, rng) = (&self.engine, &mut self.rng);
        // Loud and important, so it takes the place of a quieter voice.
        if step.is_multiple_of(3) {
            let bang = KlangVoiceCommand {
                priority: 255,
                delay_send: 0.3,
                start_sample: 0,
                ..play(KLANG_SOURCE_CLIP, extras.bang)
            };
            engine.play(&bang, None).ok();
        }
        let hit = strike(rng);
        let ringing = &mut extras.ringing[step as usize % 8];
        if engine.strike(*ringing, &hit).is_err() {
            let command = KlangVoiceCommand {
                bus: KLANG_BUS_FOLEY,
                reverb_send: 0.3,
                ..play(KLANG_SOURCE_MODAL, extras.patch)
            };
            if let Ok(voice) = engine.play_modal(&command, None, &hit) {
                *ringing = voice;
            }
        }
        for (model, voice) in (0..).zip(&extras.flowing) {
            engine.set_continuous(*voice, &flow(model, step)).ok();
        }
        for (stream, channels, phase) in &mut extras.streams {
            let samples = frames * *channels as usize;
            // Speech comes in phrases.
            let level = if step / 40 % 3 == 2 { 0.0 } else { 0.3 };
            for frame in extras.feed[..samples].chunks_mut(*channels as usize) {
                *phase = (*phase + 180.0 / 48_000.0) % 1.0;
                frame.fill(level * (2.0 * *phase - 1.0));
            }
            // SAFETY: the stream was made with this channel count.
            unsafe { engine.feed(*stream, &extras.feed[..samples], *channels) }?;
        }

        let value = |param, value| KlangParamValue { param, value };
        engine.set_params(
            &[
                value(
                    param(KLANG_TARGET_BUS, KLANG_BUS_AMBIENCE, 0, KLANG_BUS_P_GAIN),
                    sweep(step, 90, 0.3, 1.0),
                ),
                value(
                    param(KLANG_TARGET_DSP, KLANG_BUS_SFX, 0, 4),
                    sweep(step, 120, 200.0, 2_000.0),
                ),
                value(
                    param(
                        KLANG_TARGET_DSP,
                        KLANG_BUS_REVERB_SEND,
                        1,
                        KLANG_REVERB_P_ROOM_SIZE,
                    ),
                    sweep(step, 300, 0.6, 1.6),
                ),
                value(
                    param(
                        KLANG_TARGET_DSP,
                        KLANG_BUS_DELAY_SEND,
                        1,
                        KLANG_DELAY_P_TIME_L_MS,
                    ),
                    sweep(step, 200, 200.0, 450.0),
                ),
                value(
                    param(KLANG_TARGET_DSP, KLANG_BUS_FOLEY, 1, KLANG_SAT_P_DRIVE_DB),
                    sweep(step, 70, 0.0, 18.0),
                ),
                value(
                    param(KLANG_TARGET_ENGINE, 0, 0, KLANG_ENGINE_P_MASTER_GAIN),
                    sweep(step, 500, 0.7, 1.0),
                ),
            ],
            15.0,
        )?;
        let phase = step % 240;
        let snapshot = match phase {
            20 => Some((0, 1.0)),
            80 => Some((1, 1.0)),
            120 => Some((0, 0.0)),
            200 => Some((1, 0.0)),
            _ => None,
        };
        if let Some((index, weight)) = snapshot {
            engine.apply_snapshot(index, weight, 300.0)?;
        }
        if step % 50 == 10 {
            let stem = step / 50 % 4;
            let gain = if step % 100 < 50 { 0.2 } else { 1.0 };
            for track in extras.tracks {
                engine.set_stem_gain(track, stem, gain, KLANG_QUANTIZE_NEXT_BEAT)?;
            }
        }
        if phase == 150 {
            engine.transition(&KlangMusicTransition {
                track: extras.tracks[(step as usize / 240 + 1) % 2],
                quantize: KLANG_QUANTIZE_NEXT_BAR,
                fade_in_ms: 200.0,
                fade_out_ms: 400.0,
                stinger: extras.bang,
                stinger_gain: 0.7,
                ..Default::default()
            })?;
        }
        if step % 40 == 5 {
            let room = KlangAcousticState {
                wall_distance_m: [4.0, 5.0, 2.0, 1.7, 6.0, 7.0],
                wall_absorption: [0.2; 6],
                room_volume_m3: 200.0,
                rt60_s: sweep(step, 170, 0.4, 3.0),
                direct_occlusion: 0.0,
                transmission_lpf_hz: 20_000.0,
                tap_delay_ms: [11.0, 13.0, 17.0, 19.0, 23.0, 29.0],
                tap_gain: [0.2; 6],
                tap_pan: [-0.8, 0.8, 0.0, 0.0, -0.4, 0.4],
                early_gain: 0.5,
                late_gain: 0.5,
                hf_ratio: 0.5,
                pre_delay_ms: 12.0,
                blend_ms: 100.0,
                ..Default::default()
            };
            engine.set_acoustics(0, &room)?;
            let blocked = KlangAcousticState {
                direct_occlusion: 0.8,
                transmission_lpf_hz: 900.0,
                ..room
            };
            engine.set_acoustics(self.voices[any], &blocked).ok();
        }
        // An effect comes and goes, and another is bypassed.
        if step % 60 == 30 {
            let kind = if step % 120 == 30 {
                KLANG_DSP_NONE
            } else {
                KLANG_DSP_CHORUS
            };
            engine.rack(9, 0, kind, |_| {})?;
            engine.rack(KLANG_BUS_SFX, 1, KLANG_DSP_COMPRESSOR, |params| {
                params.flags = if kind == KLANG_DSP_NONE {
                    KLANG_DSP_FLAG_BYPASS
                } else {
                    0
                };
            })?;
        }
        Ok(())
    }
}

/// Six walls around a voice, which move with `phase`.
fn room(phase: u32) -> KlangAcousticState {
    let shift = |period: u32| sweep(phase, period, 0.0, 4.0);
    KlangAcousticState {
        wall_distance_m: [4.0, 5.0, 2.0, 1.7, 6.0, 7.0],
        wall_absorption: [0.2; 6],
        room_volume_m3: 200.0,
        rt60_s: 0.8,
        transmission_lpf_hz: 20_000.0,
        tap_delay_ms: [
            11.0 + shift(97),
            13.0 + shift(71),
            17.0 + shift(83),
            19.0 + shift(113),
            23.0 + shift(61),
            29.0 + shift(131),
        ],
        tap_gain: [0.3, 0.25, 0.25, 0.2, 0.15, 0.1],
        tap_pan: [-0.8, 0.8, 0.0, 0.0, -0.4, 0.4],
        early_gain: 0.5,
        late_gain: 0.5,
        hf_ratio: 0.5,
        blend_ms: 100.0,
        ..Default::default()
    }
}

/// Parameters of a continuous model that never rest.
fn flow(model: u32, step: u32) -> KlangContinuousSynthParams {
    KlangContinuousSynthParams {
        model,
        body_material: KLANG_MATERIAL_WOOD_HARD,
        surface_material: KLANG_MATERIAL_STONE_CONCRETE,
        slide_speed_mps: sweep(step, 60, 0.1, 1.5),
        normal_force_n: 20.0,
        roughness: 0.6,
        tension: 0.5,
        flow_rate_lps: sweep(step, 80, 1.0, 40.0),
        nozzle_pressure_kpa: 150.0,
        turbulence: 0.5,
        pitch_hz: sweep(step, 50, 120.0, 260.0),
        syllable_rate_hz: 6.0,
        formant_shift: 1.0,
        breathiness: 0.3,
        smoothing_ms: 30.0,
        gain: 0.3,
        ..Default::default()
    }
}
