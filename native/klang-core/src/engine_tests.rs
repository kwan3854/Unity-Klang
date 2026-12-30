//! Behaviour of the whole engine, seen from its public interface.

use crate::abi::*;
use crate::clip::ClipData;
use crate::defaults;
use crate::engine::{Controller, Renderer, create, default_config};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::f64::consts::TAU;

pub struct Rig {
    pub control: Controller,
    pub renderer: Renderer,
    /// Left channel of everything rendered so far.
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub events: Vec<KlangEvent>,
    pub latency: usize,
}

impl Rig {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    pub fn with(edit: impl FnOnce(&mut KlangEngineConfig)) -> Self {
        let mut config = default_config();
        edit(&mut config);
        let (control, renderer) = create(&config).unwrap();
        let latency = control.info().latency_frames as usize;
        Self {
            control,
            renderer,
            left: Vec::new(),
            right: Vec::new(),
            events: Vec::new(),
            latency,
        }
    }

    pub fn clip_with(
        &mut self,
        pcm: &[f32],
        channels: u32,
        edit: impl FnOnce(&mut KlangClipDesc),
    ) -> u64 {
        let mut desc = KlangClipDesc {
            struct_size: size_of::<KlangClipDesc>() as u32,
            format: KLANG_FORMAT_F32,
            channels,
            sample_rate: 48_000,
            frame_count: (pcm.len() / channels as usize) as u64,
            ..Default::default()
        };
        edit(&mut desc);
        // SAFETY: the slice is as long as the description says, and it is copied.
        let clip = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap();
        self.control.add_clip(Box::new(clip)).unwrap()
    }

    pub fn clip(&mut self, pcm: &[f32]) -> u64 {
        self.clip_with(pcm, 1, |_| {})
    }

    /// Renders in blocks of 256, with an update after each.
    pub fn render(&mut self, frames: usize) {
        let mut block = [0f32; 512];
        let mut rest = frames;
        while rest > 0 {
            let count = rest.min(256);
            let out = &mut block[..2 * count];
            self.renderer.render_interleaved(out, 2);
            for frame in out.chunks(2) {
                self.left.push(frame[0]);
                self.right.push(frame[1]);
            }
            rest -= count;
            self.control.update();
            let mut events = [KlangEvent::default(); 64];
            loop {
                let count = self.control.poll_events(&mut events);
                self.events.extend_from_slice(&events[..count]);
                if count < events.len() {
                    break;
                }
            }
        }
    }

    /// Left output from engine sample `from` on, without the latency of the limiter.
    pub fn heard(&self, from: usize, count: usize) -> &[f32] {
        &self.left[self.latency + from..][..count]
    }

    pub fn events_of(&self, kind: u32) -> Vec<KlangEvent> {
        let mine = |event: &&KlangEvent| event.kind == kind;
        self.events.iter().filter(mine).copied().collect()
    }

    pub fn state(&self, voice: u64) -> u32 {
        self.control.voice_state(voice).unwrap().state
    }
}

pub fn command(clip: u64) -> KlangVoiceCommand {
    KlangVoiceCommand {
        source: clip,
        ..defaults::voice_command()
    }
}

pub fn order(kind: u32, voice: u64) -> KlangVoiceCommand {
    KlangVoiceCommand {
        kind,
        voice,
        ..defaults::voice_command()
    }
}

fn submit(rig: &mut Rig, command: KlangVoiceCommand) {
    let mut commands = [command];
    assert_eq!(rig.control.submit(&mut commands), (1, KlangStatus::Ok));
}

pub fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (amplitude * (TAU * hz * i as f64 / 48_000.0).sin()) as f32)
        .collect()
}

/// Noise with a different value in every place, so that any shift shows.
pub fn noise(seed: u32, amplitude: f32, frames: usize) -> Vec<f32> {
    let mut rng = crate::rt::Rng::new(seed);
    (0..frames).map(|_| amplitude * rng.bipolar()).collect()
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

/// Bit equality, with a readable failure.
#[track_caller]
pub fn same(heard: &[f32], expected: &[f32]) {
    assert_eq!(heard.len(), expected.len());
    let differ = |i: &usize| heard[*i].to_bits() != expected[*i].to_bits();
    let bad: Vec<usize> = (0..heard.len()).filter(differ).collect();
    if let Some(first) = bad.first() {
        panic!(
            "{} of {} differ, first at {first}: {} instead of {}",
            bad.len(),
            heard.len(),
            heard[*first],
            expected[*first]
        );
    }
}

pub fn silent(x: &[f32]) -> bool {
    x.iter().all(|x| *x == 0.0)
}

#[test]
fn a_clip_at_unity_comes_out_bit_exact_at_its_sample() {
    let mut rig = Rig::new();
    let pcm = noise(1, 0.5, 5_000);
    let clip = rig.clip(&pcm);
    let voice = rig
        .control
        .play(
            &KlangVoiceCommand {
                start_sample: 1_001,
                user_data: 77,
                ..command(clip)
            },
            None,
        )
        .unwrap();
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_PENDING);
    rig.render(512);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_PENDING);
    rig.render(3_000);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_REAL);
    rig.render(6_000);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
    assert!(silent(&rig.left[..rig.latency + 1_001]));
    same(rig.heard(1_001, 5_000), &pcm);
    same(&rig.left, &rig.right);
    assert!(silent(&rig.left[rig.latency + 6_001..]));

    let started = rig.events_of(KLANG_EVENT_VOICE_STARTED);
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!((started.len(), ended.len()), (1, 1));
    assert_eq!((started[0].sample_time, started[0].user_data), (1_001, 77));
    assert_eq!(
        (ended[0].voice, ended[0].detail),
        (voice, KLANG_END_FINISHED)
    );
    assert_eq!(ended[0].sample_time, 6_001);
}

#[test]
fn stereo_clips_keep_their_channels_and_loops_wrap_on_the_sample() {
    let mut rig = Rig::new();
    let pcm = noise(2, 0.5, 2 * 3_000);
    let clip = rig.clip_with(&pcm, 2, |desc| {
        (desc.loop_start_frame, desc.loop_end_frame) = (500, 2_500);
    });
    let play = KlangVoiceCommand {
        loop_count: 2,
        ..command(clip)
    };
    rig.control.play(&play, None).unwrap();
    rig.render(9_000);
    let mut order: Vec<usize> = (0..2_500).collect();
    order.extend((500..2_500).chain(500..2_500).chain(2_500..3_000));
    let (left, right) = (rig.latency, rig.latency + order.len());
    for (channel, heard) in [&rig.left, &rig.right].into_iter().enumerate() {
        let expected: Vec<f32> = order.iter().map(|frame| pcm[2 * frame + channel]).collect();
        same(&heard[left..right], &expected);
        assert!(silent(&heard[right..]));
    }
}

#[test]
fn stops_act_on_the_exact_sample() {
    let mut rig = Rig::new();
    let clip = rig.clip(&vec![0.25; 20_000]);
    let play = KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_HARD_CUT,
        stop_sample: 3_333,
        fade_out_ms: 0.0,
        ..command(clip)
    };
    let voice = rig.control.play(&play, None).unwrap();
    rig.render(6_000);
    assert!(rig.heard(0, 3_333).iter().all(|x| *x == 0.25));
    assert!(silent(rig.heard(3_333, 2_000)));
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!(
        (ended[0].voice, ended[0].detail),
        (voice, KLANG_END_STOPPED)
    );
    assert_eq!(ended[0].sample_time, 3_333);

    // A stop without a time fades from the next rendered frame.
    let voice = rig.control.play(&command(clip), None).unwrap();
    rig.render(1_024);
    let now = rig.control.sample_clock() as usize;
    let stop = KlangVoiceCommand {
        fade_out_ms: 10.0,
        fade_curve: KLANG_FADE_LINEAR,
        ..order(KLANG_VOICE_CMD_STOP, voice)
    };
    submit(&mut rig, stop);
    rig.render(2_048);
    let tail = rig.heard(now - 1, 482);
    assert_eq!(tail[0], 0.25);
    assert!((tail[240] - 0.125).abs() < 1e-3, "{}", tail[240]);
    assert!(tail[481].abs() < 1e-6);
    assert!(tail.windows(2).all(|w| w[1] <= w[0]));
    assert!(silent(&rig.left[rig.latency + now + 481..]));
}

/// A voice that was virtual for a while must sound as if nothing had happened.
#[test]
fn a_stolen_voice_returns_on_the_exact_sample() {
    let pcm = noise(3, 0.02, 40_000);
    let looped = |desc: &mut KlangClipDesc| {
        (desc.loop_start_frame, desc.loop_end_frame) = (1_000, 9_777);
    };
    for pitch in [1.0, 1.37, 0.61] {
        let play = |clip| KlangVoiceCommand {
            loop_count: -1,
            pitch,
            ..command(clip)
        };
        let mut alone = Rig::new();
        let clip = alone.clip_with(&pcm, 1, looped);
        alone.control.play(&play(clip), None).unwrap();
        alone.render(48_000);

        let mut rig = Rig::new();
        let clip = rig.clip_with(&pcm, 1, looped);
        let quiet = rig.control.play(&play(clip), None).unwrap();
        rig.render(2_048);
        assert_eq!(rig.state(quiet), KLANG_VOICE_STATE_REAL);
        let bang = rig.clip(&sine(500.0, 0.001, 9_000));
        for _ in 0..64 {
            let loud = KlangVoiceCommand {
                priority: 255,
                ..command(bang)
            };
            rig.control.play(&loud, None).unwrap();
        }
        rig.render(4_096);
        assert_eq!(rig.state(quiet), KLANG_VOICE_STATE_VIRTUAL);
        rig.render(48_000 - 6_144);
        assert_eq!(rig.state(quiet), KLANG_VOICE_STATE_REAL);
        assert_eq!(rig.events_of(KLANG_EVENT_VOICE_VIRTUALIZED).len(), 1);
        assert_eq!(rig.events_of(KLANG_EVENT_VOICE_REALIZED).len(), 1);
        assert_eq!(rig.control.telemetry().voices_stolen, 1);
        // Same to the last bit once the 5 ms fade is over.
        let back = rig.events_of(KLANG_EVENT_VOICE_REALIZED)[0].sample_time as usize;
        assert!((11_000..12_500).contains(&back), "{back}");
        let from = back + 256;
        let count = 48_000 - rig.latency - from;
        assert!(
            rig.heard(from, count) == alone.heard(from, count),
            "pitch {pitch}"
        );
    }
}

#[test]
fn late_starts_are_reported_and_can_catch_up() {
    let mut rig = Rig::new();
    let pcm = noise(4, 0.5, 20_000);
    let clip = rig.clip(&pcm);
    rig.render(4_096);
    let late = KlangVoiceCommand {
        start_sample: 4_096 - 1_500,
        ..command(clip)
    };
    let catching = KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_CATCH_UP,
        ..late
    };
    rig.control.play(&catching, None).unwrap();
    rig.render(2_048);
    let events = rig.events_of(KLANG_EVENT_VOICE_LATE_START);
    assert_eq!((events.len(), events[0].value), (1, 1_500.0));
    // It enters behind a 1 ms fade at the place where it would be by now.
    same(rig.heard(4_096 + 64, 1_000), &pcm[1_564..2_564]);
    // 20 000 frames late is over before it begins.
    rig.render(40_000);
    let late = KlangVoiceCommand {
        start_sample: 1,
        ..catching
    };
    let voice = rig.control.play(&late, None).unwrap();
    rig.render(256);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
}

#[test]
fn pause_seek_and_resume_keep_the_place() {
    let mut rig = Rig::new();
    let pcm = noise(5, 0.3, 40_000);
    let clip = rig.clip(&pcm);
    let voice = rig.control.play(&command(clip), None).unwrap();
    rig.render(2_048);
    submit(&mut rig, order(KLANG_VOICE_CMD_PAUSE, voice));
    rig.render(4_096);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_PAUSED);
    let paused = rig.control.voice_state(voice).unwrap().playhead_q32 >> 32;
    // 5 ms of fade-out go by before it stands still, in whole quanta.
    assert_eq!(paused, 2_048 + 256);
    assert!(silent(rig.heard(2_048 + 256, 3_000)));

    submit(&mut rig, order(KLANG_VOICE_CMD_RESUME, voice));
    rig.render(2_048);
    let from = 6_144 + 64;
    same(rig.heard(from, 1_500), &pcm[2_304 + 64..][..1_500]);

    let seek = KlangVoiceCommand {
        source_offset_frames: 30_000,
        ..order(KLANG_VOICE_CMD_SEEK, voice)
    };
    submit(&mut rig, seek);
    rig.render(2_048);
    let from = 8_192 + 256;
    same(rig.heard(from, 1_500), &pcm[30_256..31_756]);
    let beyond = KlangVoiceCommand {
        source_offset_frames: 40_001,
        ..seek
    };
    assert_eq!(
        rig.control.submit(&mut [beyond]),
        (0, KlangStatus::InvalidArgument)
    );
}

type Edit = fn(&mut Rig, u64);

/// Every edit on a running sine: the largest step may not exceed that of the steady sine by much.
#[test]
fn edits_do_not_click() {
    let cases = [(100.0, 0.5, 2.0), (1_000.0, 0.251, 1.5)];
    for (hz, amplitude, limit) in cases {
        let pcm = sine(hz, amplitude, 96_000);
        let steady = max_step(&pcm);
        let edits: [(&str, Edit); 9] = [
            ("stop", |rig, voice| {
                submit(rig, order(KLANG_VOICE_CMD_STOP, voice));
            }),
            ("pause", |rig, voice| {
                submit(rig, order(KLANG_VOICE_CMD_PAUSE, voice));
                rig.render(2_048);
                submit(rig, order(KLANG_VOICE_CMD_RESUME, voice));
            }),
            ("seek", |rig, voice| {
                let seek = KlangVoiceCommand {
                    source_offset_frames: 50_013,
                    ..order(KLANG_VOICE_CMD_SEEK, voice)
                };
                submit(rig, seek);
            }),
            ("gain", |rig, voice| {
                let set = KlangVoiceCommand {
                    param_mask: KLANG_VOICE_PARAM_GAIN,
                    gain: 0.1,
                    ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
                };
                submit(rig, set);
            }),
            ("bus", |rig, voice| {
                let set = KlangVoiceCommand {
                    param_mask: KLANG_VOICE_PARAM_BUS,
                    bus: KLANG_BUS_FOLEY,
                    ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
                };
                submit(rig, set);
            }),
            ("low-pass", |rig, voice| {
                let set = KlangVoiceCommand {
                    param_mask: KLANG_VOICE_PARAM_LOWPASS,
                    lowpass_hz: 300.0,
                    ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
                };
                submit(rig, set);
            }),
            ("bus gain", |rig, _| {
                let value = [KlangParamValue {
                    param: KLANG_TARGET_BUS << 24 | KLANG_BUS_SFX << 16,
                    value: 0.0,
                }];
                rig.control.set_params(&value, 0.0).unwrap();
            }),
            ("steal", |rig, _| {
                let bang = rig.clip(&vec![0.0; 9_000]);
                for _ in 0..64 {
                    let loud = KlangVoiceCommand {
                        flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                        ..command(bang)
                    };
                    rig.control.play(&loud, None).unwrap();
                }
            }),
            ("mute", |rig, _| {
                let mute = KlangBusParams {
                    gain: 1.0,
                    width: 1.0,
                    flags: KLANG_BUS_FLAG_MUTE,
                    ..Default::default()
                };
                rig.control.set_bus_params(KLANG_BUS_SFX, &mute).unwrap();
            }),
        ];
        for (name, edit) in edits {
            let mut rig = Rig::new();
            let clip = rig.clip(&pcm);
            let voice = rig.control.play(&command(clip), None).unwrap();
            rig.render(4_864);
            let before = rig.left.len();
            edit(&mut rig, voice);
            rig.render(16_384);
            let step = max_step(&rig.left);
            assert!(step <= limit * steady, "{name}: {} x", step / steady);
            let changed = rig.left[before + 1_000..]
                .iter()
                .zip(&pcm[before + 1_000 - rig.latency..])
                .any(|(a, b)| (a - b).abs() > 1e-4);
            assert!(changed || name == "bus", "{name} did nothing");
        }
    }
}

#[test]
fn buses_sends_and_effects_reach_the_output() {
    let mut rig = Rig::new();
    let pcm = noise(6, 0.1, 30_000);
    let clip = rig.clip(&pcm);
    // Bus 9 under Foley, with gains that multiply, and a pre-fader send into bus 10.
    for (bus, parent) in [(9, KLANG_BUS_FOLEY), (10, KLANG_BUS_MASTER)] {
        rig.control.set_bus_parent(bus, parent).unwrap();
    }
    let gain = |gain| KlangBusParams {
        gain,
        width: 1.0,
        ..Default::default()
    };
    rig.control.set_bus_params(9, &gain(0.5)).unwrap();
    rig.control
        .set_bus_params(KLANG_BUS_FOLEY, &gain(0.5))
        .unwrap();
    rig.control.set_bus_params(10, &gain(2.0)).unwrap();
    rig.render(256);
    let play = KlangVoiceCommand {
        bus: 9,
        ..command(clip)
    };
    let start = rig.left.len();
    rig.control.play(&play, None).unwrap();
    rig.render(4_096);
    let near = |rig: &Rig, from: usize, count: usize, gain: f32| {
        let heard = rig.heard(from, count);
        let error = heard
            .iter()
            .zip(&pcm[from - start..])
            .fold(0f32, |m, (y, x)| m.max((y - gain * x).abs()));
        assert!(error < 1e-6, "gain {gain}: {error}");
    };
    near(&rig, start, 3_000, 0.25);

    let send = KlangSendParams {
        gain: 0.25,
        flags: KLANG_SEND_FLAG_PRE_FADER,
        ..Default::default()
    };
    rig.control.set_bus_send(9, 10, &send).unwrap();
    rig.render(4_096);
    near(&rig, start + 5_000, 2_000, 0.25 + 0.5);
    // The send leaves again, and its place is free for others.
    let off = KlangSendParams { gain: 0.0, ..send };
    rig.control.set_bus_send(9, 10, &off).unwrap();
    rig.render(8_192);
    near(&rig, start + 9_000, 2_000, 0.25);
    assert_eq!(
        rig.control.set_bus_parent(KLANG_BUS_FOLEY, 9),
        Err(KlangStatus::InvalidArgument),
        "a cycle"
    );

    // An EQ with a large shelf is audible, and its bypass is exact.
    let mut eq = defaults::dsp(KLANG_DSP_EQ4).unwrap();
    eq.p[1] = 12.0;
    rig.control.set_bus_dsp(9, 0, &eq).unwrap();
    let from = rig.left.len();
    rig.render(4_096);
    let energy = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
    let (with, without) = (
        energy(rig.heard(from + 2_000, 1_800)),
        energy(&pcm[from + 2_000 - start..][..1_800]) / 16.0,
    );
    assert!(with > 1.01 * without, "{with} {without}");
    eq.flags = KLANG_DSP_FLAG_BYPASS;
    rig.control.set_bus_dsp(9, 0, &eq).unwrap();
    let from = rig.left.len();
    rig.render(4_096);
    near(&rig, from + 1_500, 2_000, 0.25);
}

#[test]
fn snapshots_start_on_their_sample_and_blend_exactly() {
    let mut rig = Rig::new();
    let clip = rig.clip(&vec![0.5; 90_000]);
    rig.control.play(&command(clip), None).unwrap();
    let quiet = [KlangParamValue {
        param: KLANG_TARGET_BUS << 24 | KLANG_BUS_SFX << 16,
        value: 0.2,
    }];
    let change = KlangSnapshotTransition {
        weight: 1.0,
        duration_ms: 100.0,
        curve: KLANG_FADE_LINEAR,
        quantize: KLANG_QUANTIZE_IMMEDIATE,
        start_sample: 10_007,
    };
    assert_eq!(
        rig.control.apply_snapshot(3, &change),
        Err(KlangStatus::InvalidState)
    );
    rig.control.define_snapshot(3, &quiet).unwrap();
    rig.control.apply_snapshot(3, &change).unwrap();
    rig.render(20_480);
    // Exact on quantum edges, straight in between: it starts to move in the quantum of 10 007.
    assert!(rig.heard(0, 9_984).iter().all(|x| *x == 0.5));
    assert!((rig.heard(10_007, 1)[0] - 0.5).abs() < 2e-3);
    let y = rig.heard(10_007, 6_000);
    // 100 ms are 4 800 samples from 1 to 0.2.
    for at in [600, 2_400, 4_200] {
        let expected = 0.5 * (1.0 - 0.8 * at as f32 / 4_800.0);
        assert!(
            (y[at] - expected).abs() < 2e-3,
            "{at}: {} {expected}",
            y[at]
        );
    }
    assert!((y[5_000] - 0.1).abs() < 1e-6);

    // A new definition is heard at once, and the old block comes back.
    let other = [KlangParamValue {
        value: 0.4,
        ..quiet[0]
    }];
    for _ in 0..300 {
        rig.control.define_snapshot(3, &other).unwrap();
        rig.render(512);
    }
    assert!((rig.left[rig.left.len() - 1] - 0.0).abs() < 0.21);
    let back = KlangSnapshotTransition {
        weight: 0.0,
        start_sample: 0,
        ..change
    };
    rig.control.apply_snapshot(3, &back).unwrap();
    rig.control.play(&command(clip), None).unwrap();
    rig.render(8_192);
    assert!((rig.left[rig.left.len() - 1] - 0.5).abs() < 1e-6);
}

#[test]
fn a_destroyed_clip_fades_out_and_is_reported_once_nobody_reads_it() {
    let mut rig = Rig::with(|config| config.max_clips = 2);
    let pcm = vec![0.5f32; 40_000];
    let desc = KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels: 1,
        flags: KLANG_CLIP_FLAG_BORROW_PCM,
        sample_rate: 48_000,
        frame_count: 40_000,
        user_data: 9,
        ..Default::default()
    };
    // SAFETY: `pcm` outlives the engine.
    let clip = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap();
    let clip = rig.control.add_clip(Box::new(clip)).unwrap();
    let voice = rig.control.play(&command(clip), None).unwrap();
    rig.render(1_024);
    rig.control.destroy_clip(clip).unwrap();
    assert_eq!(
        rig.control.destroy_clip(clip),
        Err(KlangStatus::InvalidHandle)
    );
    assert_eq!(
        rig.control.play(&command(clip), None),
        Err(KlangStatus::InvalidHandle)
    );
    rig.render(1_024);
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!(ended[0].detail, KLANG_END_SOURCE_DESTROYED);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
    let released = rig.events_of(KLANG_EVENT_CLIP_RELEASED);
    assert_eq!((released.len(), released[0].user_data), (1, 9));
    assert!(max_step(&rig.left[1_024..]) < 0.01);
    // Both slots are free again, however often this happens.
    for _ in 0..10 {
        let ids = [rig.clip(&[0.1; 64]), rig.clip(&[0.1; 64])];
        rig.render(256);
        for id in ids {
            rig.control.destroy_clip(id).unwrap();
        }
        rig.render(1_024);
    }
}

/// What is set before the first sample is there from the first sample on.
#[test]
fn a_waiting_voice_takes_new_values_at_once() {
    let mut rig = Rig::new();
    let pcm = noise(12, 0.2, 9_000);
    let clip = rig.clip(&pcm);
    let play = KlangVoiceCommand {
        gain: 0.1,
        pitch: 1.5,
        ..command(clip)
    };
    let voice = rig.control.play(&play, None).unwrap();
    let set = KlangVoiceCommand {
        param_mask: KLANG_VOICE_PARAM_GAIN | KLANG_VOICE_PARAM_PITCH,
        ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
    };
    submit(&mut rig, set);
    rig.render(9_600);
    same(rig.heard(0, 9_000), &pcm);
}

#[test]
fn full_house_replaces_the_least_important_voice() {
    let mut rig = Rig::with(|config| config.max_virtual_voices = 64);
    let clip = rig.clip(&noise(7, 0.1, 48_000));
    let with = |priority| KlangVoiceCommand {
        priority,
        ..command(clip)
    };
    let voices: Vec<u64> = (0..64)
        .map(|i| rig.control.play(&with(100 + i), None).unwrap())
        .collect();
    assert_eq!(
        rig.control.play(&with(90), None),
        Err(KlangStatus::VoiceLimit)
    );
    rig.render(512);
    let new = rig.control.play(&with(200), None).unwrap();
    rig.render(512);
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!((ended.len(), ended[0].voice), (1, voices[0]));
    assert_eq!(ended[0].detail, KLANG_END_REPLACED);
    assert_eq!(rig.state(new), KLANG_VOICE_STATE_REAL);
    assert_eq!(
        rig.control.voice_state(voices[0]),
        Err(KlangStatus::InvalidHandle)
    );
    assert_eq!(rig.state(voices[1]), KLANG_VOICE_STATE_REAL);
}

#[test]
fn a_batch_takes_effect_at_one_edge_and_stops_at_the_first_refusal() {
    let mut rig = Rig::new();
    let clip = rig.clip(&noise(8, 0.1, 48_000));
    let mut batch = [
        command(clip),
        command(clip),
        order(KLANG_VOICE_CMD_PAUSE, 12_345),
        command(clip),
    ];
    assert_eq!(
        rig.control.submit(&mut batch),
        (2, KlangStatus::InvalidHandle)
    );
    assert!(batch[0].voice != 0 && batch[1].voice != 0 && batch[3].voice == 0);
    rig.render(256);
    let started = rig.events_of(KLANG_EVENT_VOICE_STARTED);
    assert_eq!(started.len(), 2);
    assert_eq!(started[0].sample_time, started[1].sample_time);
    // Stopping a bus reaches the voices of its children too.
    let stop = KlangVoiceCommand {
        bus: KLANG_BUS_MASTER,
        ..order(KLANG_VOICE_CMD_STOP_BUS, 0)
    };
    submit(&mut rig, stop);
    rig.render(1_024);
    assert_eq!(rig.state(batch[0].voice), KLANG_VOICE_STATE_ENDED);
    // A command for a voice that has just ended is no error.
    submit(&mut rig, order(KLANG_VOICE_CMD_STOP, batch[0].voice));
}

#[test]
fn the_ceiling_can_be_lowered_without_a_click() {
    let mut rig = Rig::new();
    let pcm = sine(1_000.0, 0.9, 48_000);
    let clip = rig.clip(&pcm);
    rig.control.play(&command(clip), None).unwrap();
    rig.render(9_600);
    let value = [KlangParamValue {
        param: KLANG_TARGET_ENGINE << 24 | KLANG_ENGINE_P_LIMITER_CEILING_DB,
        value: -6.0,
    }];
    rig.control.set_params(&value, 0.0).unwrap();
    rig.render(9_600);
    assert!(max_step(&rig.left) < 1.2 * max_step(&pcm));
    let peak = |x: &[f32]| x.iter().fold(0f32, |m, x| m.max(x.abs()));
    let late = peak(&rig.left[12_000..]);
    assert!((0.4..=0.502).contains(&late), "{late}");
}

// ---- Synth voices, streams and space ---------------------------------------------------------

fn trigger() -> KlangModalTrigger {
    KlangModalTrigger {
        striker_material: KLANG_MATERIAL_WOOD_HARD,
        target_material: KLANG_MATERIAL_ENAMEL_POT,
        velocity_mps: 3.0,
        mass_kg: 0.5,
        hardness: 0.7,
        strike_position: 0.3,
        size_scale: 1.0,
        damping_scale: 1.0,
        brightness: 1.0,
        gain: 1.0,
        seed: 5,
        ..Default::default()
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

#[test]
fn modal_voices_ring_on_strikes_and_end_by_themselves() {
    let mut rig = Rig::new();
    let play = defaults::voice_command();
    let hit = KlangModalTrigger {
        strike_sample: 1_000,
        ..trigger()
    };
    let voice = rig.control.play_modal(&play, None, &hit).unwrap();
    rig.render(9_600);
    assert!(silent(rig.heard(0, 1_000)));
    let first = rms(rig.heard(1_000, 2_000));
    let later = rms(rig.heard(7_000, 2_000));
    assert!(first > 0.01 && later < 0.7 * first, "{first} {later}");
    rig.control.strike(voice, &trigger()).unwrap();
    rig.render(2_400);
    assert!(rms(&rig.left[rig.left.len() - 2_000..]) > 1.2 * later);
    rig.render(48_000 * 12);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
    assert_eq!(
        rig.control.strike(voice, &trigger()),
        Err(KlangStatus::InvalidHandle)
    );
}

/// A hit while nobody listens is there when the voice comes back.
#[test]
fn a_modal_voice_keeps_ringing_while_virtual() {
    let run = |steal: bool| {
        let mut rig = Rig::new();
        let play = defaults::voice_command();
        let long = KlangModalTrigger {
            damping_scale: 0.1,
            gain: 0.3,
            ..trigger()
        };
        let voice = rig.control.play_modal(&play, None, &long).unwrap();
        rig.render(2_048);
        let bang = rig.clip(&vec![0.0; 9_000]);
        for _ in 0..if steal { 64 } else { 0 } {
            let loud = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                ..command(bang)
            };
            rig.control.play(&loud, None).unwrap();
        }
        rig.render(2_048);
        let state = rig.state(voice);
        rig.render(20_480);
        (rig, state)
    };
    let ((alone, real), (stolen, silent)) = (run(false), run(true));
    assert_eq!(
        (real, silent),
        (KLANG_VOICE_STATE_REAL, KLANG_VOICE_STATE_VIRTUAL)
    );
    let (a, b) = (alone.heard(14_000, 8_000), stolen.heard(14_000, 8_000));
    let error = a.iter().zip(b).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(rms(a) > 1e-4 && error < 0.02 * rms(a), "{} {error}", rms(a));
}

#[test]
fn continuous_voices_follow_their_mailbox() {
    let mut rig = Rig::new();
    let mut params = KlangContinuousSynthParams {
        model: KLANG_CONTINUOUS_WIND,
        turbulence: 0.6,
        flow_rate_lps: 60.0,
        smoothing_ms: 50.0,
        gain: 1.0,
        ..Default::default()
    };
    let play = defaults::voice_command();
    let voice = rig.control.play_continuous(&play, None, &params).unwrap();
    rig.render(24_000);
    let loud = rms(rig.heard(12_000, 11_000));
    params.gain = 0.1;
    rig.control.set_continuous(voice, &params).unwrap();
    rig.render(48_000);
    let soft = rms(rig.heard(48_000, 23_000));
    assert!(loud > 1e-3 && soft < 0.3 * loud, "{loud} {soft}");
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_REAL);
}

fn stream(rig: &mut Rig, flags: u32) -> (u64, crate::stream::StreamWriter) {
    let desc = KlangPcmStreamDesc {
        struct_size: size_of::<KlangPcmStreamDesc>() as u32,
        sample_rate: 48_000,
        channels: 1,
        flags,
        capacity_frames: 16_384,
        target_latency_ms: 20.0,
        user_data: 0,
    };
    rig.control.create_stream(&desc).unwrap()
}

#[test]
fn borrowed_floats_must_be_safe_before_analysis() {
    let desc = KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        sample_rate: 48_000,
        channels: 1,
        flags: KLANG_CLIP_FLAG_BORROW_PCM | KLANG_CLIP_FLAG_HQ_2X,
        frame_count: 2,
        ..Default::default()
    };
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::from_bits(1),
        -1001.,
    ] {
        let samples = [0., bad];
        // SAFETY: two initialized samples live throughout the call and result check.
        let result = unsafe { ClipData::build(&desc, samples.as_ptr().cast()) };
        assert_eq!(result.err(), Some(KlangStatus::InvalidArgument));
    }
}

#[test]
fn a_supply_cannot_install_into_another_engine() {
    let (mut a, _) = create(&default_config()).unwrap();
    let (mut b, _) = create(&default_config()).unwrap();
    let result = a.feature(|features, _| {
        b.feature(|_, desk| features.live.configure(KLANG_LIVE_FLAG_VOICES, desk))
    });
    assert_eq!(result, Err(KlangStatus::InvalidState));
}

#[test]
fn streams_wait_for_their_prefill_and_survive_an_underrun() {
    let mut rig = Rig::new();
    let (id, mut writer) = stream(&mut rig, 0);
    let play = KlangVoiceCommand {
        source_kind: KLANG_SOURCE_PCM_STREAM,
        source: id,
        ..command(0)
    };
    let voice = rig.control.play(&play, None).unwrap();
    assert_eq!(
        rig.control.play(&play, None),
        Err(KlangStatus::InvalidState),
        "one reader per ring"
    );
    let pcm = noise(9, 0.3, 30_000);
    assert_eq!(writer.write(&pcm[..900]), 900);
    rig.render(2_048);
    assert!(silent(&rig.left), "20 ms are 960 frames");
    assert_eq!(writer.write(&pcm[900..5_000]), 4_100);
    rig.render(4_096);
    let start = rig.left.iter().position(|x| *x != 0.0).unwrap() - rig.latency;
    assert!(start <= 2_048 + 64, "{start}");
    let start = start - start % 64;
    same(rig.heard(start + 300, 2_000), &pcm[300..2_300]);
    rig.render(4_096);
    assert_eq!(rig.events_of(KLANG_EVENT_PCM_UNDERRUN).len(), 1);
    assert!(silent(&rig.left[rig.left.len() - 1_000..]));
    assert_eq!(rig.control.telemetry().pcm_underruns, 1);
    assert!(max_step(&rig.left) < 0.65);

    writer.write(&pcm[5_000..8_000]);
    writer.end();
    rig.render(9_600);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
    // The end of a stream is no underrun.
    assert_eq!(rig.events_of(KLANG_EVENT_PCM_UNDERRUN).len(), 1);
    rig.control.destroy_stream(id).unwrap();
    rig.render(1_024);
}

#[test]
fn voice_chat_opens_its_gate_and_reports_an_envelope() {
    let mut rig = Rig::new();
    let (id, mut writer) = stream(&mut rig, KLANG_PCM_FLAG_VOICE_CHAT);
    let play = KlangVoiceCommand {
        source_kind: KLANG_SOURCE_PCM_STREAM,
        source: id,
        flags: KLANG_VOICE_FLAG_EMIT_ENVELOPE,
        bus: KLANG_BUS_VOICE,
        ..command(0)
    };
    let mut position = defaults::spatial();
    position.position = [-3.0, 0.0, 0.0];
    let voice = rig.control.play(&play, Some(&position)).unwrap();
    // Half a second of speech, then half a second of quiet noise.
    let mut pcm = sine(300.0, 0.3, 24_000);
    pcm.extend(noise(3, 0.001, 24_000));
    let mut envelopes = Vec::new();
    for chunk in pcm.chunks(480) {
        writer.write(chunk);
        rig.render(480);
        envelopes.push(rig.control.envelopes().next().copied().unwrap_or_default());
    }
    let (talk, rest) = (envelopes[40], envelopes[95]);
    assert_eq!((talk.voice, talk.speaking), (voice, 1));
    assert!(talk.rms > 0.1 && talk.peak < 0.5, "{talk:?}");
    assert!(rest.speaking == 0 && rest.rms < 0.002, "{rest:?}");
    let (left, right) = (
        rms(&rig.left[10_000..20_000]),
        rms(&rig.right[10_000..20_000]),
    );
    // The head throws little shadow at 300 Hz.
    assert!(left > 1.01 * right && right > 0.01, "{left} {right}");
}

#[test]
fn distance_direction_and_occlusion_shape_a_spatial_voice() {
    let level = |position: [f32; 3], occlusion: f32, mode: u32| {
        let mut rig = Rig::new();
        let clip = rig.clip(&noise(10, 0.4, 24_000));
        let params = KlangSpatialParams {
            position,
            mode,
            ..defaults::spatial()
        };
        let voice = rig.control.play(&command(clip), Some(&params)).unwrap();
        let state = KlangAcousticState {
            direct_occlusion: occlusion,
            transmission_lpf_hz: 800.0,
            ..Default::default()
        };
        rig.control.set_acoustic_state(voice, &state).unwrap();
        rig.render(12_000);
        [
            rms(&rig.left[4_000..12_000]),
            rms(&rig.right[4_000..12_000]),
        ]
    };
    let hrtf = KLANG_SPATIAL_HRTF;
    let [l, r] = level([2.0, 0.0, 0.0], 0.0, hrtf);
    assert!(r > 1.5 * l, "right of the listener: {l} {r}");
    let [front_l, front_r] = level([0.0, 0.0, 2.0], 0.0, hrtf);
    assert!((front_l / front_r - 1.0).abs() < 0.01);
    let [far, _] = level([0.0, 0.0, 20.0], 0.0, hrtf);
    assert!(far < 0.3 * front_l, "{far} {front_l}");
    let [muffled, _] = level([0.0, 0.0, 2.0], 0.7, hrtf);
    assert!(muffled < 0.5 * front_l, "{muffled} {front_l}");
    let [l, r] = level([9.0, 0.0, 0.0], 0.0, KLANG_SPATIAL_2D);
    assert!(l == r && l > 0.0);
}

/// A room that answers once, from the left, 100 ms after the direct sound.
fn echoing() -> KlangAcousticState {
    let mut room = KlangAcousticState {
        early_gain: 1.0,
        transmission_lpf_hz: 20_000.0,
        ..Default::default()
    };
    (room.tap_delay_ms[0], room.tap_gain[0], room.tap_pan[0]) = (100.0, 0.5, -1.0);
    room
}

#[test]
fn walls_answer_after_the_clip_is_over() {
    let mut rig = Rig::new();
    let clip = rig.clip(&noise(12, 0.4, 960));
    rig.control.set_acoustic_state(0, &echoing()).unwrap();
    let front = KlangSpatialParams {
        position: [0.0, 0.0, 1.0],
        ..defaults::spatial()
    };
    let voice = rig.control.play(&command(clip), Some(&front)).unwrap();
    rig.render(1_536);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
    // The answer needs no clip.
    rig.control.destroy_clip(clip).unwrap();
    rig.render(9_600);
    let start = rig.left.iter().position(|x| *x != 0.0).unwrap() - rig.latency;
    let direct = rms(rig.heard(start, 960));
    assert!(rms(rig.heard(start + 1_400, 3_000)) < 1e-3 * direct);
    let answer = rms(rig.heard(start + 4_800, 960));
    assert!((0.4..0.6).contains(&(answer / direct)), "{answer} {direct}");
    let right = &rig.right[rig.latency + start + 4_700..];
    assert!(rms(&right[..1_200]) < 1e-3 * direct);
    assert!(silent(rig.heard(start + 6_000, 2_000)));
}

/// More sounds end than there are lanes for their reflections.
#[test]
fn a_crowd_of_echoes_makes_room_without_a_click() {
    let run = |real: u32| {
        let mut rig = Rig::with(|config| config.max_real_voices = real);
        let smooth: Vec<f32> = sine(300.0, 0.02, 1_600)
            .iter()
            .enumerate()
            .map(|(i, x)| x * (core::f32::consts::PI * i as f32 / 1_600.0).sin())
            .collect();
        let clip = rig.clip(&smooth);
        let mut room = echoing();
        room.tap_delay_ms[0] = 40.0;
        rig.control.set_acoustic_state(0, &room).unwrap();
        // About 50 sounds and 60 reflections at a time.
        for index in 0..400 {
            let angle = index as f32;
            let place = KlangSpatialParams {
                position: [angle.sin(), 0.0, angle.cos()],
                ..defaults::spatial()
            };
            rig.control.play(&command(clip), Some(&place)).unwrap();
            if index % 4 == 3 {
                rig.render(128);
            }
        }
        rig.render(9_600);
        assert!(silent(&rig.left[rig.left.len() - 1_000..]));
        assert_eq!(rig.events_of(KLANG_EVENT_VOICE_ENDED).len(), 400);
        rig
    };
    let (roomy, tight) = (run(128), run(64));
    let loudest = |rig: &Rig| rig.left.iter().fold(0f32, |m, x| m.max(x.abs()));
    println!("{} {}", max_step(&roomy.left), max_step(&tight.left));
    assert!(loudest(&tight) > 0.02);
    // A cut in the middle of a wave would be a step of up to the whole level.
    assert!(max_step(&tight.left) < 2.0 * max_step(&roomy.left));
}

/// Layers of one contact are loaded in advance and let go together.
#[test]
fn a_body_that_waited_starts_like_any_other() {
    let run = |wait: bool| {
        let mut rig = Rig::new();
        rig.render(256);
        let play = KlangVoiceCommand {
            flags: if wait {
                KLANG_VOICE_FLAG_START_PAUSED
            } else {
                0
            },
            ..defaults::voice_command()
        };
        if wait {
            let voice = rig.control.play_modal(&play, None, &trigger()).unwrap();
            rig.render(1_024);
            submit(&mut rig, order(KLANG_VOICE_CMD_RESUME, voice));
        } else {
            rig.render(1_024);
            rig.control.play_modal(&play, None, &trigger()).unwrap();
        }
        rig.render(4_800);
        rig.heard(0, 5_000).to_vec()
    };
    let (waited, plain) = (run(true), run(false));
    assert!(rms(&plain) > 0.01);
    same(&waited, &plain);
}

#[test]
fn a_paused_body_goes_on_where_it_stopped() {
    let mut rig = Rig::new();
    let play = defaults::voice_command();
    let voice = rig.control.play_modal(&play, None, &trigger()).unwrap();
    rig.render(9_600);
    let before = rms(rig.heard(7_000, 1_500));
    submit(&mut rig, order(KLANG_VOICE_CMD_PAUSE, voice));
    rig.render(48_000 * 20);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_PAUSED);
    assert!(silent(&rig.left[rig.left.len() - 40_000..]));
    let start = rig.left.len() - rig.latency;
    submit(&mut rig, order(KLANG_VOICE_CMD_RESUME, voice));
    rig.render(4_800);
    let after = rms(rig.heard(start + 500, 1_500));
    assert!((0.7..1.0).contains(&(after / before)), "{before} {after}");
    rig.render(48_000 * 10);
    assert_eq!(rig.state(voice), KLANG_VOICE_STATE_ENDED);
}

/// SPEC 02 section 3: every voice brings the first reflections of its own place.
#[test]
fn a_reverb_that_follows_the_room_adds_no_second_set_of_taps() {
    let level = |flags: u32| {
        let mut rig = Rig::new();
        let clip = rig.clip(&noise(13, 0.3, 480));
        rig.control.set_acoustic_state(0, &echoing()).unwrap();
        let mut reverb = defaults::dsp(KLANG_DSP_REVERB).unwrap();
        reverb.flags = flags;
        reverb.p[KLANG_REVERB_P_LATE_GAIN as usize] = 0.0;
        rig.control
            .set_bus_dsp(KLANG_BUS_REVERB_SEND, 0, &reverb)
            .unwrap();
        rig.render(4_800);
        let send = KlangVoiceCommand {
            reverb_send: 1.0,
            ..command(clip)
        };
        rig.control.play(&send, None).unwrap();
        rig.render(9_600);
        // The dry sound is over by then.
        rms(rig.heard(5_600, 6_000))
    };
    assert!(level(0) > 1e-3, "the pattern of the reverb itself");
    assert!(level(KLANG_DSP_FLAG_FOLLOW_ACOUSTICS) < 1e-9);
}

#[test]
fn hostile_requests_are_refused_and_do_not_disturb_the_output() {
    let mut rig = Rig::new();
    let clip = rig.clip(&noise(11, 0.1, 48_000));
    let good = command(clip);
    let voice = rig.control.play(&good, None).unwrap();
    let nan = f32::NAN;
    let bad = [
        KlangVoiceCommand { gain: nan, ..good },
        KlangVoiceCommand { pitch: 0.0, ..good },
        KlangVoiceCommand { bus: 31, ..good },
        KlangVoiceCommand {
            bus: u32::MAX,
            ..good
        },
        KlangVoiceCommand {
            flags: 1 << 30,
            ..good
        },
        KlangVoiceCommand {
            fade_curve: 9,
            ..good
        },
        KlangVoiceCommand {
            source_kind: 7,
            ..good
        },
        KlangVoiceCommand {
            source_offset_frames: u64::MAX,
            ..good
        },
        KlangVoiceCommand {
            fade_in_ms: f32::INFINITY,
            ..good
        },
    ];
    for command in bad {
        assert_eq!(
            rig.control.play(&command, None),
            Err(KlangStatus::InvalidArgument),
            "{command:?}"
        );
    }
    for source in [0, 1, u64::MAX, clip ^ 1 << 33] {
        let command = KlangVoiceCommand { source, ..good };
        assert_eq!(
            rig.control.play(&command, None),
            Err(KlangStatus::InvalidHandle)
        );
    }
    let mut spatial = defaults::spatial();
    spatial.position[1] = nan;
    assert_eq!(
        rig.control.set_spatial(voice, &spatial),
        Err(KlangStatus::InvalidArgument)
    );
    let mut dsp = defaults::dsp(KLANG_DSP_REVERB).unwrap();
    dsp.p[0] = f32::INFINITY;
    assert_eq!(
        rig.control.set_bus_dsp(KLANG_BUS_SFX, 0, &dsp),
        Err(KlangStatus::InvalidArgument)
    );
    rig.render(4_096);
    assert_eq!(rig.control.telemetry().sanitized_samples, 0);
    assert!(rms(&rig.left[1_000..]) > 0.01);
}

/// Bad loans are refused. Copied samples are repaired before the bus sees them.
#[test]
fn damaged_pcm_is_rejected_or_repaired_before_rendering() {
    let mut rig = Rig::new();
    let mut pcm = vec![0.1f32; 20_000];
    pcm[5_000..5_010].fill(f32::NAN);
    pcm[6_000] = f32::INFINITY;
    pcm[7_000] = 1e38;
    let desc = KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels: 1,
        flags: KLANG_CLIP_FLAG_BORROW_PCM,
        sample_rate: 48_000,
        frame_count: 20_000,
        ..Default::default()
    };
    // SAFETY: initialized samples live through validation. Discard any unexpected result.
    let refused = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) };
    assert_eq!(refused.err(), Some(KlangStatus::InvalidArgument));
    let desc = KlangClipDesc { flags: 0, ..desc };
    // SAFETY: pcm contains frame_count mono samples and is copied immediately.
    let clip = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap();
    let clip = rig.control.add_clip(Box::new(clip)).unwrap();
    let play = KlangVoiceCommand {
        lowpass_hz: 5_000.0,
        ..command(clip)
    };
    rig.control.play(&play, None).unwrap();
    rig.render(19_200);
    assert!(rig.left.iter().all(|x| x.is_finite() && x.abs() < 1.0));
    assert!((rig.heard(18_000, 1)[0] - 0.1).abs() < 1e-3);
    assert_eq!(rig.control.telemetry().sanitized_samples, 0);
}

#[test]
fn features_see_the_voices_and_can_end_them() {
    let mut rig = Rig::new();
    let clip = rig.clip(&sine(440.0, 0.5, 48_000));
    let spatial = KlangSpatialParams {
        position: [0.0, 0.0, 2.0],
        ..defaults::spatial()
    };
    let near = rig.control.play(&command(clip), Some(&spatial)).unwrap();
    let plain = rig.control.play(&command(clip), None).unwrap();
    let living = |rig: &mut Rig| {
        rig.control
            .feature(|_, desk| desk.living().collect::<Vec<_>>())
    };
    let before = living(&mut rig);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].audibility_db, crate::dsp::SILENCE_DB);
    rig.render(512);
    let moved = KlangSpatialParams {
        position: [3.0, 0.0, 0.0],
        ..spatial
    };
    rig.control.set_spatial(near, &moved).unwrap();
    let after = living(&mut rig);
    assert_eq!((after[0].voice, after[1].voice), (near, plain));
    assert_eq!(after[0].position, Some(moved.position));
    assert_eq!((after[1].position, after[1].source), (None, clip));
    assert!(after[1].audibility_db > -12.0);
    let gain = KlangBusParams {
        gain: 0.5,
        width: 1.0,
        ..Default::default()
    };
    rig.control.set_bus_params(KLANG_BUS_SFX, &gain).unwrap();
    rig.render(4_800);
    let chain = rig.control.feature(|_, desk| {
        assert_eq!(desk.now, 512 + 4_800);
        desk.end_voice(near, 2.0, KLANG_END_STOLEN).unwrap();
        // A voice that is gone is no reason to complain.
        desk.end_voice(u64::MAX, 2.0, KLANG_END_STOLEN).unwrap();
        desk.bus_chain(KLANG_BUS_SFX)
    });
    assert!((chain - 0.5).abs() < 1e-6, "{chain}");
    rig.render(512);
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!(ended.len(), 1);
    assert_eq!((ended[0].voice, ended[0].detail), (near, KLANG_END_STOLEN));
    rig.control.feature(|_, desk| {
        assert_eq!(desk.slot(near), Err(KlangStatus::InvalidHandle));
        assert_eq!(desk.slot(plain), Ok(1));
        assert_eq!(desk.living().count(), 1);
    });
}

#[test]
fn a_voice_of_an_unknown_instance_does_not_start() {
    let mut rig = Rig::new();
    let clip = rig.clip(&sine(440.0, 0.5, 4_800));
    let stray = KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_INSTANCE,
        user_data: instance_voice(7 << 32 | 1, 0),
        ..command(clip)
    };
    let refused = rig.control.play(&stray, None);
    assert_eq!(refused, Err(KlangStatus::InvalidHandle));
    rig.render(512);
    assert!(rig.events.is_empty() && rig.left.iter().all(|x| *x == 0.0));
}

#[cfg(not(feature = "desktop"))]
#[test]
fn portable_engine_plays_memory_banks_without_a_file_worker() {
    use crate::worker::Bytes;
    let mut rig = Rig::with(|config| config.tier = KLANG_TIER_ULTRA_COMPACT);
    let pcm = [4096i16; klang_codec::adpcm::FRAMES];
    let bank = klang_codec::adpcm::encode(&pcm, 1).unwrap();
    let desc = KlangEncodedClipDesc {
        struct_size: size_of::<KlangEncodedClipDesc>() as u32,
        storage: KLANG_STORAGE_ADPCM_RAM,
        channels: 1,
        sample_rate: 48000,
        frame_count: pcm.len() as u64,
        rms_db: -18.,
        ..Default::default()
    };
    let id = rig
        .control
        .feature(|features, desk| {
            assert_eq!(
                features.media.configure(&defaults::streaming(), desk),
                Err(KlangStatus::UnsupportedFormat)
            );
            features.media.create(&desc, Bytes::Memory(&bank), desk)
        })
        .unwrap();
    drop(bank);
    rig.control.play(&command(id), None).unwrap();
    rig.render(512);
    assert!(rig.heard(0, 256).iter().all(|x| (*x - 0.125).abs() < 1e-5));
    assert_eq!(
        rig.control.info().capabilities & u64::from(KLANG_CAP_CODEC_VORBIS | KLANG_CAP_CODEC_OPUS),
        0
    );
}

#[test]
fn sample_fade_tracks_the_clip_end_at_double_pitch() {
    let mut rig = Rig::new();
    let clip = rig.clip(&sine(440.0, 0.1, 48_000));
    let play = KlangVoiceCommand {
        // Fade at the natural end, without an absolute stop.
        flags: 1 << 8,
        pitch: 2.0,
        fade_out_ms: 200.0,
        ..command(clip)
    };
    rig.control.play(&play, None).unwrap();
    rig.render(26_000);
    let steady = rms(rig.heard(8_000, 2_000));
    assert!(steady > 0.01);
    assert!(rms(rig.heard(23_000, 1_000)) < steady * 0.15);
    let ended = rig.events_of(KLANG_EVENT_VOICE_ENDED);
    assert_eq!(ended[0].detail, KLANG_END_FINISHED);
    assert_eq!(ended[0].sample_time, 24_000);
}

#[test]
fn telemetry_reports_a_bus_sleeping_after_its_last_voice() {
    let mut rig = Rig::new();
    rig.render(48_000);
    let idle = rig.control.telemetry().active_buses;
    let clip = rig.clip(&sine(440.0, 0.1, 48_000));
    rig.control.play(&command(clip), None).unwrap();
    rig.render(24_000);
    let live = rig.control.telemetry().active_buses;
    assert!(live > idle);
    rig.render(96_000);
    assert_eq!(rig.control.telemetry().active_buses, idle);
}

#[test]
fn changing_output_rate_keeps_the_voice_and_clock() {
    let mut rig = Rig::new();
    let clip = rig.clip(&sine(1000.0, 0.1, 48_000));
    let mut play = command(clip);
    play.loop_count = -1;
    let id = rig.control.play(&play, None).unwrap();
    rig.render(4_800);
    let bytes = rig.control.info().memory_bytes;
    let mut expected = 4_800i64;
    for rate in [44_100u32, 96_000, 32_000, 8_000, 192_000, 48_000] {
        rig.control
            .set_output_rate(&mut rig.renderer, rate)
            .unwrap();
        let begin = rig.left.len();
        rig.render(rate as usize / 2);
        expected += 24_000;
        let signal = &rig.left[begin + rate as usize / 10..];
        let crossings = signal
            .windows(2)
            .filter(|p| p[0] < 0.0 && p[1] >= 0.0)
            .count();
        assert!(
            (399..=401).contains(&crossings),
            "rate {rate} crossings {crossings}"
        );
        assert!((0.05..0.08).contains(&rms(signal)));
        assert!((rig.control.sample_clock() as i64 - expected).abs() <= 64);
        assert!(rig.control.voice_state(id).is_ok());
    }
    assert_eq!(rig.control.info().memory_bytes, bytes);
    assert_eq!(
        rig.control.set_output_rate(&mut rig.renderer, 0),
        Err(KlangStatus::InvalidArgument)
    );
}

#[test]
fn output_conversion_is_independent_of_callback_size() {
    let run = |rate: u32, block: usize| {
        let mut rig = Rig::new();
        let clip = rig.clip(&noise(1, 0.3, 4800));
        rig.control.play(&command(clip), None).unwrap();
        rig.control
            .set_output_rate(&mut rig.renderer, rate)
            .unwrap();
        let mut out = vec![0.0; rate as usize / 5];
        for chunk in out.chunks_mut(2 * block) {
            rig.renderer.render_interleaved(chunk, 2);
        }
        out
    };
    for rate in [44_100, 96_000] {
        assert_eq!(run(rate, 7), run(rate, 512));
    }
}
