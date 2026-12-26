//! The reference of gate N7.6 (`SPEC_04` 11.1): one minute of a host that knows ABI 1.0 only.
//!
//! ```sh
//! cargo run --release -p klang-bench --example compat_session -- target/compat.wav [reference.wav]
//! ```
//!
//! Writes the audio as a 32-bit float WAV and the events beside it as `compat.events.txt`. With a
//! reference it also compares both, and fails above -120 dBFS or on any other event.
//!
//! Tag `v02-abi10` holds this file as v0.1 rendered it. **Do not change what it does**: everything it
//! plays is made here, from one seed, with calls and values of ABI 1.0. Every engine function of
//! ABI 1.0 is used at least once.

use klang_bench::engine::{Engine, Outcome};
use klang_bench::{AudioReport, write_wav};
use klang_core::abi::*;
use klang_core::rt::Rng;
use klang_ffi::*;
use std::error::Error;
use std::f32::consts::TAU;
use std::fmt::Write as _;
use std::io::BufWriter;
use std::path::Path;
use std::process::ExitCode;

const RATE: usize = 48_000;
/// Frames of one callback, and callbacks between two game frames.
const BLOCK: usize = 256;
const CALLBACKS: usize = 3;
const STEP: usize = BLOCK * CALLBACKS;
/// 60 s.
const STEPS: u32 = (60 * RATE / STEP) as u32;
const LOOPS: usize = 96;
/// Bus ids of this session: a radio below Voice, a chorus below Ambience, a plain group below SFX.
const RADIO: u32 = 8;
const CHORUS: u32 = 9;
const GROUP: u32 = 10;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let result = match (args.next(), args.next()) {
        (Some(out), reference) => run(Path::new(&out), reference.as_deref().map(Path::new)),
        _ => Err("usage: compat_session OUT.wav [REFERENCE.wav]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &Path, reference: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let (audio, events) = session().map_err(|status| format!("the engine answered {status:?}"))?;
    if let Some(directory) = out.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let file = BufWriter::new(std::fs::File::create(out)?);
    write_wav(file, &audio, 2, RATE as u32)?;
    std::fs::write(out.with_extension("events.txt"), &events)?;
    let report = AudioReport::measure(&audio, RATE as u32);
    println!(
        "{}: {} frames, {} events, {:.1} LUFS, true peak {:.2} dB, {} not finite",
        out.display(),
        report.frames,
        events.lines().filter(|line| !line.starts_with('#')).count(),
        report.integrated_lufs,
        report.true_peak_db,
        report.non_finite
    );
    let Some(reference) = reference else {
        return Ok(());
    };
    let expected: Vec<f32> = std::fs::read(reference)?
        .get(44..)
        .unwrap_or_default()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect();
    if expected.len() != audio.len() {
        return Err("the reference has another length".into());
    }
    let pairs = audio.iter().zip(&expected).enumerate();
    // NaN must not hide a difference.
    let worst = pairs
        .map(|(index, (a, b))| (index, (a - b).abs()))
        .map(|(index, x)| (index, if x.is_nan() { f32::INFINITY } else { x }))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or_default();
    let same_events = std::fs::read_to_string(reference.with_extension("events.txt"))? == events;
    println!(
        "against {}: largest difference {:.1} dBFS at frame {}, events {}",
        reference.display(),
        20.0 * worst.1.log10(),
        worst.0 / 2,
        if same_events { "identical" } else { "differ" }
    );
    if worst.1 > 1e-6 || !same_events {
        return Err("the session does not sound as it did with ABI 1.0".into());
    }
    Ok(())
}

fn ok(status: KlangStatus) -> Outcome {
    match status {
        KlangStatus::Ok => Ok(()),
        error => Err(error),
    }
}

/// Renders the session: interleaved stereo and one line per event.
fn session() -> Outcome<(Vec<f32>, String)> {
    let mut session = Session::new()?;
    let mut audio = vec![0f32; STEPS as usize * STEP * 2];
    for (step, frame) in (0..STEPS).zip(audio.as_chunks_mut::<{ 2 * STEP }>().0) {
        session.act(step)?;
        session.engine.update()?;
        session.note()?;
        for block in frame.as_chunks_mut::<{ 2 * BLOCK }>().0 {
            session.engine.render(block)?;
        }
    }
    session.engine.update()?;
    session.note()?;
    session.summary()?;
    Ok((audio, session.log))
}

/// One second that loops without a seam: a few partials and some noise.
fn texture(rng: &mut Rng, hz: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let turns = i as f32 / frames as f32;
            let tone: f32 = (1..=5)
                .map(|k| (TAU * (hz * k as f32).round() * turns).sin() / k as f32)
                .sum();
            0.3 * tone + 0.1 * rng.bipolar()
        })
        .collect()
}

/// A decaying hit.
fn hit(rng: &mut Rng, hz: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let fade = (-6.9 * i as f32 / frames as f32).exp();
            let tone = (TAU * hz * i as f32 / RATE as f32).sin();
            (0.6 * tone + 0.3 * rng.bipolar()) * fade
        })
        .collect()
}

/// Both channels of a stereo sound, interleaved.
fn pair(left: &[f32], right: &[f32]) -> Vec<f32> {
    left.iter().zip(right).flat_map(|(l, r)| [*l, *r]).collect()
}

fn clip(channels: u32, sample_rate: u32, flags: u32, user_data: u64) -> KlangClipDesc {
    KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels,
        flags,
        sample_rate,
        user_data,
        ..Default::default()
    }
}

/// Goes from `low` to `high` and back in `period` steps.
fn sweep(step: u32, period: u32, low: f32, high: f32) -> f32 {
    let phase = (step % period) as f32 / period as f32;
    low + (high - low) * (0.5 - 0.5 * (TAU * phase).cos())
}

fn value(target: u32, bus: u32, slot: u32, index: u32, value: f32) -> KlangParamValue {
    KlangParamValue {
        param: target << 24 | bus << 16 | slot << 8 | index,
        value,
    }
}

/// The room around the listener.
fn room(rt60_s: f32, direct_occlusion: f32) -> KlangAcousticState {
    KlangAcousticState {
        wall_distance_m: [4.0, 5.0, 2.0, 1.7, 6.0, 7.0],
        wall_absorption: [0.2; 6],
        room_volume_m3: 200.0,
        rt60_s,
        direct_occlusion,
        transmission_lpf_hz: 900.0,
        tap_delay_ms: [11.0, 13.0, 17.0, 19.0, 23.0, 29.0],
        tap_gain: [0.2, 0.18, 0.16, 0.14, 0.12, 0.1],
        tap_pan: [-0.8, 0.8, 0.0, 0.0, -0.4, 0.4],
        early_gain: 0.5,
        late_gain: 0.5,
        hf_ratio: 0.5,
        pre_delay_ms: 12.0,
        blend_ms: 100.0,
        reserved: 0,
    }
}

/// Parameters of a continuous model that never rest.
fn flow(model: u32, step: u32) -> KlangContinuousSynthParams {
    KlangContinuousSynthParams {
        model,
        body_material: KLANG_MATERIAL_WOOD_HARD,
        surface_material: KLANG_MATERIAL_STONE_CONCRETE,
        flags: 0,
        slide_speed_mps: sweep(step, 160, 0.1, 1.5),
        normal_force_n: 20.0,
        roughness: 0.6,
        tension: 0.5,
        flow_rate_lps: sweep(step, 200, 1.0, 40.0),
        splash_litres: if model == KLANG_CONTINUOUS_WATER {
            1.0 + (step / 300) as f32
        } else {
            0.0
        },
        nozzle_pressure_kpa: 150.0,
        turbulence: 0.5,
        pitch_hz: sweep(step, 90, 120.0, 260.0),
        syllable_rate_hz: 6.0,
        formant_shift: 1.0,
        breathiness: 0.3,
        phrase: 0,
        emotion: 0,
        smoothing_ms: 30.0,
        gain: 0.3,
    }
}

/// A looping voice that circles the origin.
#[derive(Clone, Copy)]
struct Emitter {
    voice: KlangVoiceId,
    angle: f32,
    speed: f32,
    params: KlangSpatialParams,
}

struct Stream {
    id: KlangPcmStreamId,
    channels: u32,
    frames: usize,
    phase: f32,
}

struct Session {
    engine: Engine,
    rng: Rng,
    log: String,
    /// Calls that were refused, for example because the house was full.
    refused: u32,
    /// Source of `user_data`.
    count: u64,
    loops: [KlangClipId; 4],
    hits: [KlangClipId; 2],
    doomed: KlangClipId,
    patch: KlangSynthId,
    emitters: Vec<Emitter>,
    ringing: [KlangVoiceId; 4],
    flowing: [KlangVoiceId; 6],
    streams: Vec<Stream>,
    tracks: [KlangMusicTrackId; 2],
    events: Vec<KlangEvent>,
}

impl Session {
    fn new() -> Outcome<Self> {
        let engine = Engine::new(|config| {
            // Whatever the library is, this host was built against 1.0.
            config.abi_version = 0x0001_0000;
            config.random_seed = 0x5EED_0010;
        })?;
        let mut rng = Rng::new(0xC0_4A7);
        let rate = RATE as u32;
        let hq = KLANG_CLIP_FLAG_HQ_2X;
        let sixteen: Vec<i16> = texture(&mut rng, 330.0, RATE)
            .iter()
            .map(|x| (32_767.0 * x.clamp(-1.0, 1.0)) as i16)
            .collect();
        let wide = [
            texture(&mut rng, 165.0, RATE),
            texture(&mut rng, 166.0, RATE),
        ];
        // Loop points that do not fit, so that the engine hides the seam.
        let rough = KlangClipDesc {
            loop_start_frame: 3_001,
            loop_end_frame: 40_123,
            ..clip(1, 44_100, 0, 4)
        };
        let loops = [
            engine.clip(clip(1, rate, hq, 1), &texture(&mut rng, 110.0, RATE))?,
            engine.clip_i16(clip(1, rate, 0, 2), &sixteen)?,
            engine.clip(
                clip(2, rate, hq | KLANG_CLIP_FLAG_PITCH_MIPS, 3),
                &pair(&wide[0], &wide[1]),
            )?,
            engine.clip(rough, &texture(&mut rng, 97.3, 44_100))?,
        ];
        let sides = [hit(&mut rng, 140.0, 19_200), hit(&mut rng, 150.0, 19_200)];
        let hits = [
            engine.clip(clip(1, rate, 0, 5), &hit(&mut rng, 90.0, 12_000))?,
            engine.clip(clip(2, rate, 0, 6), &pair(&sides[0], &sides[1]))?,
        ];
        let doomed = engine.clip(clip(1, rate, 0, 7), &texture(&mut rng, 250.0, RATE))?;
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
        let mut session = Self {
            engine,
            rng,
            log: String::from("# sample kind detail voice user track bar.beat.sub marker value\n"),
            refused: 0,
            count: 1_000,
            loops,
            hits,
            doomed,
            patch,
            emitters: Vec::with_capacity(LOOPS),
            ringing: [0; 4],
            flowing: [0; 6],
            streams: Vec::new(),
            tracks: [0; 2],
            events: vec![KlangEvent::default(); 256],
        };
        session.mixer()?;
        session.tracks = [
            session.track(120.0, 24_000, 0)?,
            session.track(144.0, 20_000, 1)?,
        ];
        session.crowd()?;
        session.bodies()?;
        session.listen(0)?;
        Ok(session)
    }

    fn unit(&mut self) -> f32 {
        0.5 + 0.5 * self.rng.bipolar()
    }

    /// PLAY with the defaults of ABI 1.0, written out.
    fn play(&mut self, source_kind: u32, source: u64) -> KlangVoiceCommand {
        self.count += 1;
        KlangVoiceCommand {
            kind: KLANG_VOICE_CMD_PLAY,
            source_kind,
            source,
            bus: KLANG_BUS_SFX,
            priority: 128,
            gain: 1.0,
            pitch: 1.0,
            width: 1.0,
            fade_out_ms: 5.0,
            lowpass_hz: 22_000.0,
            ramp_ms: 10.0,
            user_data: self.count,
            ..Default::default()
        }
    }

    /// Counts what the engine may refuse without harm.
    fn tried<T>(&mut self, outcome: Outcome<T>) -> Option<T> {
        self.refused += u32::from(outcome.is_err());
        outcome.ok()
    }

    /// Submits commands one by one, so that one refusal does not hold up the others.
    fn order(&mut self, commands: &mut [KlangVoiceCommand]) {
        for command in commands {
            let (_, status) = self.engine.submit(core::slice::from_mut(command));
            self.tried(ok(status));
        }
    }

    fn mixer(&self) -> Outcome {
        let engine = &self.engine;
        for (bus, parent) in [
            (RADIO, KLANG_BUS_VOICE),
            (CHORUS, KLANG_BUS_AMBIENCE),
            (GROUP, KLANG_BUS_SFX),
        ] {
            engine.set_parent(bus, parent)?;
        }
        for bus in [KLANG_BUS_MASTER, KLANG_BUS_MUSIC, KLANG_BUS_AMBIENCE] {
            engine.rack(bus, 0, KLANG_DSP_EQ4, |eq| {
                for (gain, db) in [(1, 2.0), (5, -3.0), (9, 1.5), (13, -2.0)] {
                    eq.p[gain] = db;
                }
            })?;
        }
        engine.rack(KLANG_BUS_SFX, 1, KLANG_DSP_COMPRESSOR, |_| {})?;
        engine.rack(KLANG_BUS_FOLEY, 1, KLANG_DSP_SATURATOR, |_| {})?;
        engine.rack(KLANG_BUS_VOICE, 1, KLANG_DSP_GATE, |_| {})?;
        engine.rack(KLANG_BUS_MUSIC, 1, KLANG_DSP_DUCKER, |ducker| {
            ducker.key_bus = KLANG_BUS_VOICE;
        })?;
        engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |reverb| {
            reverb.flags = KLANG_DSP_FLAG_FOLLOW_ACOUSTICS;
        })?;
        engine.rack(KLANG_BUS_DELAY_SEND, 0, KLANG_DSP_DELAY, |delay| {
            delay.mode = KLANG_DELAY_MODE_TAPE;
            delay.p[KLANG_DELAY_P_WOW_DEPTH_MS as usize] = 1.0;
            delay.p[KLANG_DELAY_P_SYNC_BEATS as usize] = 0.5;
        })?;
        engine.rack(RADIO, 0, KLANG_DSP_RADIO, |_| {})?;
        engine.rack(CHORUS, 0, KLANG_DSP_CHORUS, |_| {})?;
        engine.set_send(KLANG_BUS_FOLEY, KLANG_BUS_REVERB_SEND, 0.3)?;
        let pre = KlangSendParams {
            gain: 0.2,
            ramp_ms: 10.0,
            flags: KLANG_SEND_FLAG_PRE_FADER,
            reserved: 0,
        };
        // SAFETY: a valid local.
        ok(unsafe {
            klang_bus_set_send(engine.handle(), KLANG_BUS_MUSIC, KLANG_BUS_DELAY_SEND, &pre)
        })?;
        let curve: [f32; KLANG_ROLLOFF_CURVE_POINTS as usize] =
            core::array::from_fn(|point| (1.0 - point as f32 / 31.0).powi(2));
        // SAFETY: the stated number of points.
        ok(unsafe {
            klang_engine_set_rolloff_curve(
                engine.handle(),
                2,
                curve.as_ptr(),
                KLANG_ROLLOFF_CURVE_POINTS,
            )
        })?;
        let rt60 = KLANG_REVERB_P_RT60_S;
        engine.define_snapshot(
            0,
            &[
                value(KLANG_TARGET_BUS, KLANG_BUS_SFX, 0, KLANG_BUS_P_GAIN, 0.4),
                value(KLANG_TARGET_DSP, KLANG_BUS_MUSIC, 0, 13, -18.0),
            ],
        )?;
        engine.define_snapshot(
            1,
            &[value(KLANG_TARGET_DSP, KLANG_BUS_REVERB_SEND, 0, rt60, 5.0)],
        )
    }

    /// Three stems of eight beats, with a marker after the third.
    fn track(&mut self, bpm: f64, beat: usize, index: u32) -> Outcome<KlangMusicTrackId> {
        let mut desc = KlangMusicTrackDesc {
            struct_size: size_of::<KlangMusicTrackDesc>() as u32,
            stem_count: 3,
            bus: KLANG_BUS_MUSIC,
            bpm,
            beats_per_bar: 4,
            beat_unit: 4,
            subdivisions: 2,
            // The second track starts with an upbeat and loops from its second beat.
            first_downbeat_frame: u64::from(index) * beat as u64,
            loop_start_frame: u64::from(index) * beat as u64,
            loop_end_frame: 8 * beat as u64,
            user_data: 50 + u64::from(index),
            ..Default::default()
        };
        for stem in 0..3 {
            let mut pcm = vec![0f32; 8 * beat];
            for start in 0..8usize {
                let hz = 80.0 * (stem + 1) as f32 * if start.is_multiple_of(3) { 1.5 } else { 1.0 };
                let note = hit(&mut self.rng, hz, beat);
                for (x, y) in pcm.iter_mut().skip(start * beat).zip(note) {
                    *x += 0.25 * y;
                }
            }
            desc.stems[stem] = self
                .engine
                .clip(clip(1, RATE as u32, 0, 60 + stem as u64), &pcm)?;
            desc.stem_gain[stem] = 1.0;
        }
        let marker = KlangMusicMarker {
            frame: 3 * beat as u64,
            marker_id: 1,
            flags: 0,
        };
        self.engine.track(&desc, &[marker])
    }

    /// More looping voices than can sound at once.
    fn crowd(&mut self) -> Outcome {
        for index in 0..LOOPS {
            let radius = 1.5 + 45.0 * self.unit() * self.unit();
            let mut params = KlangSpatialParams {
                position: [0.0, 4.0 * self.rng.bipolar(), radius],
                forward: [0.0, 0.0, 1.0],
                min_distance_m: 1.0,
                max_distance_m: 60.0,
                rolloff_factor: 1.0,
                rolloff: index as u32 / 3 % 4,
                doppler_factor: 1.0,
                spatial_blend: 1.0,
                cone_inner_deg: 360.0,
                cone_outer_deg: 360.0,
                cone_outer_gain: 1.0,
                air_absorption: 1.0,
                mode: KLANG_SPATIAL_HRTF,
                rolloff_curve: 2,
                ..Default::default()
            };
            match index % 12 {
                3 => params.mode = KLANG_SPATIAL_STEREO_PAN,
                5 => params.mode = KLANG_SPATIAL_2D,
                7 => (params.cone_inner_deg, params.cone_outer_gain) = (90.0, 0.2),
                8 => (params.spread_deg, params.source_radius_m) = (120.0, 3.0),
                9 => params.spatial_blend = 0.6,
                _ => {}
            }
            let emitter = Emitter {
                voice: 0,
                angle: TAU * self.unit(),
                speed: 0.6 * self.rng.bipolar(),
                params,
            };
            self.emitters.push(emitter);
            self.spin(index, 0.0);
            self.start(index);
        }
        Ok(())
    }

    /// Moves emitter `index` along its circle.
    fn spin(&mut self, index: usize, seconds: f32) {
        let Emitter {
            angle,
            speed,
            params,
            ..
        } = &mut self.emitters[index];
        let [x, _, z] = params.position;
        let radius = (x * x + z * z).sqrt();
        *angle = (*angle + *speed * seconds) % TAU;
        let (sin, cos) = angle.sin_cos();
        params.position = [radius * sin, params.position[1], radius * cos];
        params.velocity = [*speed * radius * cos, 0.0, -*speed * radius * sin];
    }

    /// Starts the looping voice of emitter `index`.
    fn start(&mut self, index: usize) {
        let source = self.loops[index % 4];
        let command = KlangVoiceCommand {
            flags: match index % 16 {
                1 => KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                2 => KLANG_VOICE_FLAG_EMIT_ENVELOPE,
                4 => KLANG_VOICE_FLAG_HARD_CUT,
                _ => 0,
            },
            bus: [
                KLANG_BUS_SFX,
                KLANG_BUS_FOLEY,
                KLANG_BUS_AMBIENCE,
                CHORUS,
                GROUP,
            ][index % 5],
            loop_count: -1,
            source_offset_frames: (36_000.0 * self.unit()) as u64,
            gain: 0.12,
            pitch: 0.55 + 1.1 * self.unit(),
            pan: self.rng.bipolar(),
            width: 1.5 * self.unit(),
            lowpass_hz: 3_000.0 + 20_000.0 * self.unit(),
            highpass_hz: if index.is_multiple_of(3) { 120.0 } else { 0.0 },
            reverb_send: 0.2,
            fade_in_ms: 20.0 * self.unit(),
            fade_curve: index as u32 % 3,
            ..self.play(KLANG_SOURCE_CLIP, source)
        };
        let started = self
            .engine
            .play(&command, Some(&self.emitters[index].params));
        if let Some(voice) = self.tried(started) {
            self.emitters[index].voice = voice;
        }
    }

    fn strike(&mut self) -> KlangModalTrigger {
        KlangModalTrigger {
            striker_material: KLANG_MATERIAL_WOOD_HARD,
            target_material: (15.99 * self.unit()) as u32,
            surface_modifier: 0,
            max_modes: 0,
            velocity_mps: 1.0 + 5.0 * self.unit(),
            mass_kg: 0.2 + self.unit(),
            hardness: self.unit(),
            strike_position: self.unit(),
            size_scale: 0.5 + self.unit(),
            damping_scale: 0.5 + self.unit(),
            brightness: 0.5 + self.unit(),
            wetness: 0.5 * self.unit(),
            strike_sample: 0,
            gain: 0.4,
            seed: (1e6 * self.unit()) as u32,
        }
    }

    fn bodies(&mut self) -> Outcome {
        for index in 0..4 {
            let command = KlangVoiceCommand {
                bus: KLANG_BUS_FOLEY,
                priority: 200,
                gain: 0.6,
                reverb_send: 0.3,
                delay_send: 0.2,
                ..self.play(KLANG_SOURCE_MODAL, if index < 2 { self.patch } else { 0 })
            };
            let trigger = self.strike();
            self.ringing[index] = self.engine.play_modal(&command, None, &trigger)?;
        }
        for model in 0..6 {
            let command = KlangVoiceCommand {
                bus: CHORUS,
                priority: 200,
                gain: 0.35,
                pan: 0.3 * model as f32 - 0.75,
                ..self.play(KLANG_SOURCE_CONTINUOUS, 0)
            };
            self.flowing[model as usize] =
                self.engine
                    .play_continuous(&command, None, &flow(model, 0))?;
        }
        Ok(())
    }

    /// Walks and turns the head. The listener owns speakers for a while.
    fn listen(&self, step: u32) -> Outcome {
        let yaw = sweep(step, 900, -1.2, 1.2);
        let speakers = (2_500..2_750).contains(&step);
        self.engine.set_listener(&KlangListenerParams {
            position: [
                sweep(step, 1_300, -4.0, 4.0),
                0.0,
                sweep(step, 1_700, 0.0, 3.0),
            ],
            velocity: [0.0; 3],
            forward: [yaw.sin(), 0.0, yaw.cos()],
            up: [0.0, 1.0, 0.0],
            head_radius_m: 0.0875,
            output_mode: if speakers {
                KLANG_LISTENER_SPEAKERS
            } else {
                KLANG_LISTENER_HEADPHONES
            },
            reserved: [0; 2],
        })
    }

    /// The work of one game frame.
    fn act(&mut self, step: u32) -> Outcome {
        for index in 0..LOOPS {
            self.spin(index, STEP as f32 / RATE as f32);
        }
        let voices: Vec<_> = self.emitters.iter().map(|e| e.voice).collect();
        let params: Vec<_> = self.emitters.iter().map(|e| e.params).collect();
        self.engine.set_spatial(&voices, &params)?;
        self.listen(step)?;
        if step < 3_600 {
            self.voices(step);
            self.shots(step);
            self.automation(step)?;
            self.music(step)?;
        }
        self.pcm(step)?;
        self.assets(step)
    }

    /// Changes looping voices in every way there is.
    fn voices(&mut self, step: u32) {
        let index = self.rng.next_u32() as usize % LOOPS;
        let next = (index + 1) % LOOPS;
        let base = |kind, voice| KlangVoiceCommand {
            kind,
            voice,
            ramp_ms: 25.0,
            fade_in_ms: 15.0,
            fade_out_ms: 15.0,
            pitch: 1.0,
            ..Default::default()
        };
        let (voice, other) = (self.emitters[index].voice, self.emitters[next].voice);
        match step % 9 {
            0 => {
                self.order(&mut [base(KLANG_VOICE_CMD_STOP, voice)]);
                self.start(index);
            }
            2 => {
                let mut change = [KlangVoiceCommand {
                    param_mask: KLANG_VOICE_PARAM_GAIN
                        | KLANG_VOICE_PARAM_PITCH
                        | KLANG_VOICE_PARAM_PAN
                        | KLANG_VOICE_PARAM_WIDTH
                        | KLANG_VOICE_PARAM_LOWPASS
                        | KLANG_VOICE_PARAM_HIGHPASS
                        | KLANG_VOICE_PARAM_REVERB_SEND
                        | KLANG_VOICE_PARAM_DELAY_SEND
                        | KLANG_VOICE_PARAM_PRIORITY,
                    gain: 0.05 + 0.15 * self.unit(),
                    pitch: 0.4 + 2.4 * self.unit(),
                    pan: self.rng.bipolar(),
                    width: 2.0 * self.unit(),
                    lowpass_hz: 400.0 + 20_000.0 * self.unit(),
                    highpass_hz: 200.0 * self.unit(),
                    reverb_send: 0.4 * self.unit(),
                    delay_send: 0.2 * self.unit(),
                    priority: 100 + (56.0 * self.unit()) as u32,
                    ..base(KLANG_VOICE_CMD_SET_PARAMS, voice)
                }];
                self.order(&mut change);
            }
            4 => self.order(&mut [
                KlangVoiceCommand {
                    source_offset_frames: 777 * u64::from(step % 40),
                    ..base(KLANG_VOICE_CMD_SEEK, voice)
                },
                base(KLANG_VOICE_CMD_PAUSE, other),
            ]),
            // The voices paused above are among these sooner or later.
            6 => {
                let mut all: Vec<_> = self
                    .emitters
                    .iter()
                    .skip(step as usize / 9 % 4)
                    .step_by(4)
                    .map(|emitter| base(KLANG_VOICE_CMD_RESUME, emitter.voice))
                    .collect();
                self.order(&mut all);
            }
            7 => self.order(&mut [KlangVoiceCommand {
                param_mask: KLANG_VOICE_PARAM_BUS | KLANG_VOICE_PARAM_LOOP_COUNT,
                bus: if step.is_multiple_of(2) {
                    GROUP
                } else {
                    CHORUS
                },
                loop_count: if step.is_multiple_of(5) { 3 } else { -1 },
                ..base(KLANG_VOICE_CMD_SET_PARAMS, voice)
            }]),
            _ => {}
        }
        if step % 1_000 == 700 {
            self.order(&mut [KlangVoiceCommand {
                bus: GROUP,
                fade_out_ms: 200.0,
                ..base(KLANG_VOICE_CMD_STOP_BUS, 0)
            }]);
            for index in (4..LOOPS).step_by(5) {
                self.start(index);
            }
        }
        if step % 25 == 3
            && let Ok(state) = self.engine.state(voice)
        {
            let (now, state, head) = (step as usize * STEP, state.state, state.playhead_q32);
            let _ = writeln!(self.log, "# {now} voice {voice:x} state {state} at {head}");
        }
    }

    /// One-shots: early, late, on the beat, struck, and with every kind of end.
    fn shots(&mut self, step: u32) {
        let now = u64::from(step) * STEP as u64;
        if step.is_multiple_of(7) {
            let source = self.hits[step as usize / 7 % 2];
            let mut shot = KlangVoiceCommand {
                priority: 220,
                gain: 0.5,
                pan: self.rng.bipolar(),
                pitch: 0.7 + self.unit(),
                delay_send: 0.2,
                ..self.play(KLANG_SOURCE_CLIP, source)
            };
            match step / 7 % 6 {
                0 => shot.start_sample = now + 1_111,
                1 => {
                    shot.flags = KLANG_VOICE_FLAG_CATCH_UP;
                    shot.start_sample = now.saturating_sub(3_000);
                }
                2 => shot.quantize = KLANG_QUANTIZE_NEXT_BEAT,
                3 => (shot.stop_sample, shot.fade_out_ms) = (now + 4_000, 30.0),
                4 => (shot.loop_count, shot.flags) = (2, KLANG_VOICE_FLAG_HARD_CUT),
                _ => shot.flags = KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE,
            }
            if step / 7 % 4 == 3 {
                // Through the batch call, which knows no position.
                self.order(&mut [shot]);
            } else {
                let place = self.emitters[step as usize % LOOPS].params;
                let started = self
                    .engine
                    .play(&shot, (step.is_multiple_of(2)).then_some(&place));
                self.tried(started);
            }
        }
        if step % 11 == 5 {
            let index = step as usize / 11 % 4;
            let trigger = self.strike();
            if self.engine.strike(self.ringing[index], &trigger).is_err() {
                let command = KlangVoiceCommand {
                    bus: KLANG_BUS_FOLEY,
                    gain: 0.6,
                    reverb_send: 0.3,
                    ..self.play(KLANG_SOURCE_MODAL, if index < 2 { self.patch } else { 0 })
                };
                let place = self.emitters[step as usize % LOOPS].params;
                let struck = self.engine.play_modal(&command, Some(&place), &trigger);
                if let Some(voice) = self.tried(struck) {
                    self.ringing[index] = voice;
                }
            }
        }
        for model in 0..6 {
            let voice = self.flowing[model as usize];
            let params = flow(model, step);
            if self.engine.set_continuous(voice, &params).is_err() {
                // It had said all it had to say.
                let command = KlangVoiceCommand {
                    bus: CHORUS,
                    gain: 0.35,
                    ..self.play(KLANG_SOURCE_CONTINUOUS, 0)
                };
                let started = self.engine.play_continuous(&command, None, &params);
                if let Some(voice) = self.tried(started) {
                    self.flowing[model as usize] = voice;
                }
            }
        }
    }

    /// Mixer moves, snapshots and rooms.
    fn automation(&mut self, step: u32) -> Outcome {
        let engine = &self.engine;
        let bus = |bus, index, x| value(KLANG_TARGET_BUS, bus, 0, index, x);
        engine.set_params(
            &[
                bus(
                    KLANG_BUS_AMBIENCE,
                    KLANG_BUS_P_GAIN,
                    sweep(step, 390, 0.3, 1.0),
                ),
                bus(
                    KLANG_BUS_MUSIC,
                    KLANG_BUS_P_WIDTH,
                    sweep(step, 700, 0.5, 1.5),
                ),
                value(
                    KLANG_TARGET_DSP,
                    KLANG_BUS_AMBIENCE,
                    0,
                    4,
                    sweep(step, 520, 200.0, 2_000.0),
                ),
                value(
                    KLANG_TARGET_SEND,
                    KLANG_BUS_FOLEY,
                    KLANG_BUS_REVERB_SEND,
                    0,
                    sweep(step, 610, 0.1, 0.5),
                ),
                value(
                    KLANG_TARGET_ENGINE,
                    0,
                    0,
                    KLANG_ENGINE_P_MASTER_GAIN,
                    sweep(step, 1_500, 0.8, 1.0),
                ),
            ],
            15.0,
        )?;
        match step % 800 {
            120 => engine.apply_snapshot(0, 1.0, 400.0)?,
            300 => engine.apply_snapshot(1, 0.7, 900.0)?,
            420 => engine.apply_snapshot(0, 0.0, 250.0)?,
            640 => engine.apply_snapshot(1, 0.0, 600.0)?,
            // Redefined while nobody uses it.
            700 => engine.define_snapshot(0, &[bus(KLANG_BUS_SFX, KLANG_BUS_P_GAIN, 0.5)])?,
            _ => {}
        }
        if step % 90 == 10 {
            let rt60_s = sweep(step, 1_100, 0.4, 3.0);
            engine.set_acoustics(0, &room(rt60_s, 0.0))?;
            let voice = self.emitters[step as usize % LOOPS].voice;
            // The voice may have ended.
            engine.set_acoustics(voice, &room(rt60_s, 0.8)).ok();
        }
        let flags = match step {
            1_000 => Some((KLANG_BUS_AMBIENCE, KLANG_BUS_FLAG_MUTE)),
            1_060 => Some((KLANG_BUS_AMBIENCE, 0)),
            1_900 => Some((GROUP, KLANG_BUS_FLAG_SOLO)),
            1_950 => Some((GROUP, 0)),
            2_100 => Some((KLANG_BUS_MUSIC, KLANG_BUS_FLAG_BYPASS_RACK)),
            2_200 => Some((KLANG_BUS_MUSIC, 0)),
            _ => None,
        };
        if let Some((bus, flags)) = flags {
            let params = KlangBusParams {
                gain: 0.9,
                width: 1.0,
                balance: 0.0,
                ramp_ms: 20.0,
                flags,
                reserved: 0,
            };
            engine.set_bus(bus, &params)?;
        }
        match step {
            // An effect goes and another takes its place; a bus moves.
            800 => engine.rack(CHORUS, 0, KLANG_DSP_NONE, |_| {}),
            1_200 => engine.rack(CHORUS, 0, KLANG_DSP_EQ4, |eq| eq.p[5] = 6.0),
            1_600 => engine.rack(CHORUS, 0, KLANG_DSP_CHORUS, |_| {}),
            1_700 => engine.rack(KLANG_BUS_SFX, 1, KLANG_DSP_COMPRESSOR, |params| {
                params.flags = KLANG_DSP_FLAG_BYPASS;
            }),
            2_300 => engine.set_parent(GROUP, KLANG_BUS_FOLEY),
            2_900 => engine.set_parent(GROUP, KLANG_BUS_SFX),
            _ => Ok(()),
        }
    }

    fn music(&mut self, step: u32) -> Outcome {
        let (engine, [slow, fast]) = (&self.engine, self.tracks);
        let change = KlangMusicTransition {
            fade_in_ms: 200.0,
            fade_out_ms: 300.0,
            ..Default::default()
        };
        match step {
            20 => {
                let clock = KlangMusicClockDesc {
                    bpm: 100.0,
                    beats_per_bar: 3,
                    beat_unit: 4,
                    subdivisions: 2,
                    flags: 0,
                    origin_sample: 0,
                };
                // SAFETY: a valid local.
                ok(unsafe { klang_music_set_clock(engine.handle(), &clock) })
            }
            // SAFETY: null stops the clock.
            400 => ok(unsafe { klang_music_set_clock(engine.handle(), core::ptr::null()) }),
            450 => engine.transition(&KlangMusicTransition {
                track: slow,
                ..change
            }),
            900 => engine.set_stem_gain(slow, 1, 0.2, KLANG_QUANTIZE_NEXT_BEAT),
            1_100 => engine.set_stem_gain(slow, 1, 1.0, KLANG_QUANTIZE_NEXT_BAR),
            1_300 => engine.transition(&KlangMusicTransition {
                track: fast,
                quantize: KLANG_QUANTIZE_NEXT_BAR,
                stinger: self.hits[1],
                stinger_gain: 0.7,
                ..change
            }),
            2_000 => engine.transition(&KlangMusicTransition {
                track: slow,
                quantize: KLANG_QUANTIZE_NEXT_MARKER,
                exit_marker: 1,
                entry_marker: 1,
                ..change
            }),
            2_600 => engine.transition(&KlangMusicTransition {
                track: fast,
                quantize: KLANG_QUANTIZE_NEXT_BEAT,
                fade_curve: KLANG_FADE_LINEAR,
                sync_position: 1,
                ..change
            }),
            3_400 => engine.transition(&KlangMusicTransition {
                quantize: KLANG_QUANTIZE_NEXT_BAR,
                ..change
            }),
            _ => Ok(()),
        }?;
        if step % 200 == 199 {
            let mut at = KlangMusicPosition::default();
            // SAFETY: a valid local.
            ok(unsafe { klang_music_get_position(engine.handle(), &mut at) })?;
            let (track, time, next) = (at.track, at.sample_time, at.next_bar_sample);
            let _ = writeln!(
                self.log,
                "# {time} music {track:x} {} {}.{}.{} next bar {next}",
                at.running, at.bar, at.beat, at.subdivision
            );
        }
        Ok(())
    }

    /// Speech in phrases, a stereo stream, and one that runs dry.
    fn pcm(&mut self, step: u32) -> Outcome {
        let made = match step {
            100 => Some((1, KLANG_PCM_FLAG_VOICE_CHAT, STEP)),
            300 => Some((2, 0, STEP)),
            1_500 => Some((1, 0, STEP * 9 / 10)),
            _ => None,
        };
        if let Some((channels, flags, frames)) = made {
            let desc = KlangPcmStreamDesc {
                struct_size: size_of::<KlangPcmStreamDesc>() as u32,
                sample_rate: RATE as u32,
                channels,
                flags,
                capacity_frames: 16_384,
                target_latency_ms: 40.0,
                user_data: 0,
            };
            let mut id = 0;
            // SAFETY: valid locals.
            ok(unsafe { klang_pcm_stream_create(self.engine.handle(), &desc, &mut id) })?;
            let command = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL | KLANG_VOICE_FLAG_EMIT_ENVELOPE,
                bus: if flags == 0 { KLANG_BUS_VOICE } else { RADIO },
                gain: 0.5,
                ..self.play(KLANG_SOURCE_PCM_STREAM, id)
            };
            let place = self.emitters[1].params;
            self.engine.play(&command, (flags != 0).then_some(&place))?;
            self.streams.push(Stream {
                id,
                channels,
                frames,
                phase: 0.0,
            });
        }
        let level = if step / 60 % 3 == 2 { 0.0 } else { 0.3 };
        let mut pcm = [0f32; 2 * STEP];
        for stream in &mut self.streams {
            let samples = stream.frames * stream.channels as usize;
            for frame in pcm[..samples].chunks_mut(stream.channels as usize) {
                stream.phase = (stream.phase + 180.0 / RATE as f32) % 1.0;
                frame.fill(level * (2.0 * stream.phase - 1.0));
            }
            // SAFETY: whole frames of this stream.
            unsafe {
                self.engine
                    .feed(stream.id, &pcm[..samples], stream.channels)
            }?;
        }
        if step == 2_400 || step == 3_600 {
            let gone = self.streams.remove(0);
            ok(klang_pcm_stream_end(self.engine.handle(), gone.id))?;
            if step == 3_600 {
                ok(klang_pcm_stream_destroy(self.engine.handle(), gone.id))?;
            }
        }
        Ok(())
    }

    /// Assets that go while they are heard, and the end of everything.
    fn assets(&mut self, step: u32) -> Outcome {
        let handle = self.engine.handle();
        match step {
            500 => {
                for _ in 0..3 {
                    let command = KlangVoiceCommand {
                        loop_count: -1,
                        priority: 255,
                        gain: 0.2,
                        ..self.play(KLANG_SOURCE_CLIP, self.doomed)
                    };
                    let started = self.engine.play(&command, None);
                    self.tried(started);
                }
                Ok(())
            }
            640 => ok(klang_clip_destroy(handle, self.doomed)),
            3_580 => ok(klang_music_track_destroy(handle, self.tracks[0])),
            3_590 => ok(klang_synth_patch_destroy(handle, self.patch)),
            3_600 => ok(klang_engine_stop_all(handle, 250.0)),
            _ => Ok(()),
        }
    }

    /// Writes down the events since the last call.
    fn note(&mut self) -> Outcome {
        loop {
            let events = self.engine.poll(&mut self.events)?;
            if events.is_empty() {
                return Ok(());
            }
            for e in events {
                let _ = writeln!(
                    self.log,
                    "{} {} {} {:x} {} {:x} {}.{}.{} {} {}",
                    e.sample_time,
                    e.kind,
                    e.detail,
                    e.voice,
                    e.user_data,
                    e.track,
                    e.bar,
                    e.beat,
                    e.subdivision,
                    e.marker_id,
                    e.value
                );
            }
        }
    }

    /// Counters, and which meters and envelopes there are. Their levels follow from the audio.
    fn summary(&mut self) -> Outcome {
        let handle = self.engine.handle();
        let mut clock = 0;
        let mut meters = [KlangMeterFrame::default(); KLANG_MAX_BUSES as usize];
        let mut envelopes = [KlangVoiceEnvelope::default(); 64];
        let [mut buses, mut speaking] = [0; 2];
        // SAFETY: valid locals of the stated lengths.
        unsafe {
            ok(klang_engine_get_sample_clock(handle, &mut clock))?;
            ok(klang_engine_read_meters(
                handle,
                meters.as_mut_ptr(),
                KLANG_MAX_BUSES,
                &mut buses,
            ))?;
            ok(klang_engine_read_voice_envelopes(
                handle,
                envelopes.as_mut_ptr(),
                64,
                &mut speaking,
            ))?;
        }
        let t = self.engine.telemetry()?;
        let info = self.engine.info()?;
        let _ = writeln!(
            self.log,
            "# clock {clock}, latency {}, stolen {}, underruns {}, sanitized {}, rejected {}, dropped {}, refused {}, meters {buses}, envelopes {speaking}",
            info.latency_frames,
            t.voices_stolen,
            t.pcm_underruns,
            t.sanitized_samples,
            t.commands_rejected,
            t.telemetry_dropped,
            self.refused,
        );
        Ok(())
    }
}
