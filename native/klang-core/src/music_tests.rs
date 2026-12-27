//! Interactive music, checked against what comes out of the speakers.

use crate::abi::*;
use crate::engine_tests::{Rig, command, noise, same, silent};
use alloc::vec::Vec;

/// Frames of a bar at 48 kHz: 4/4 at 125 bpm has 23 040 per beat.
const BEAT: usize = 23_040;
const BAR: usize = 4 * BEAT;

fn desc(stems: &[u64]) -> KlangMusicTrackDesc {
    let mut desc = KlangMusicTrackDesc {
        struct_size: size_of::<KlangMusicTrackDesc>() as u32,
        stem_count: stems.len() as u32,
        bus: KLANG_BUS_MUSIC,
        bpm: 125.0,
        beats_per_bar: 4,
        beat_unit: 4,
        subdivisions: 1,
        stem_gain: [1.0; 8],
        user_data: 42,
        ..Default::default()
    };
    desc.stems[..stems.len()].copy_from_slice(stems);
    desc
}

fn change(track: u64) -> KlangMusicTransition {
    KlangMusicTransition {
        track,
        ..Default::default()
    }
}

/// `value` at each of `frames`, silence elsewhere.
fn clicks(length: usize, value: f32, frames: impl IntoIterator<Item = usize>) -> Vec<f32> {
    let mut pcm = vec![0.0; length];
    for frame in frames {
        pcm[frame] = value;
    }
    pcm
}

/// Engine samples at which the output is not silent.
fn hits(rig: &Rig) -> Vec<(u64, f32)> {
    let heard = rig.left[rig.latency..].iter().enumerate();
    heard
        .filter(|(_, x)| x.abs() > 1e-3)
        .map(|(at, x)| (at as u64, *x))
        .collect()
}

/// A click on every beat of the recording must coincide with the events, loop after loop, even when
/// the loop is not a whole number of samples per beat.
#[test]
fn beats_markers_and_loops_match_the_audio() {
    let mut rig = Rig::new();
    let bpm = 133.7;
    let per_beat = 48_000.0 * 60.0 / bpm;
    // A pick-up of 700 frames, an intro bar, and a loop of two bars in 3/4.
    let beat = |n: usize| 700 + (n as f64 * per_beat).round() as usize;
    let length = beat(9) + 9_000;
    let pcm = clicks(length, 0.5, (0..10).map(beat));
    let clip = rig.clip(&pcm);
    let markers = [
        KlangMusicMarker {
            frame: beat(1) as u64,
            marker_id: 1,
            flags: 0,
        },
        KlangMusicMarker {
            frame: beat(5) as u64,
            marker_id: 5,
            flags: 0,
        },
    ];
    let track = rig
        .control
        .create_track(
            &KlangMusicTrackDesc {
                bpm,
                beats_per_bar: 3,
                marker_count: 2,
                first_downbeat_frame: 700,
                loop_start_frame: beat(3) as u64,
                loop_end_frame: beat(9) as u64,
                ..desc(&[clip])
            },
            &markers,
        )
        .unwrap();
    rig.render(1_000);
    rig.control.transition(&change(track)).unwrap();
    rig.render(48_000 * 20);

    let started = rig.events_of(KLANG_EVENT_MUSIC_TRANSITION);
    assert_eq!((started.len(), started[0].track), (1, track));
    let start = started[0].sample_time;
    let audible: Vec<u64> = hits(&rig).iter().map(|(at, _)| *at).collect();
    let grid: Vec<KlangEvent> = rig
        .events
        .iter()
        .filter(|event| matches!(event.kind, KLANG_EVENT_MUSIC_BAR | KLANG_EVENT_MUSIC_BEAT))
        .copied()
        .collect();
    assert!(audible.len() > 40);
    // The last quanta of audio are still in the limiter.
    let times: Vec<u64> = grid.iter().map(|event| event.sample_time).collect();
    assert_eq!(times[..audible.len()], audible);

    // Bars count on from the intro and start again with the loop.
    let numbers: Vec<(u32, u32)> = grid.iter().map(|event| (event.bar, event.beat)).collect();
    let bar = |bar: u32| (0..3).map(move |beat| (bar, beat));
    let expected: Vec<(u32, u32)> = bar(0)
        .chain((0..8).flat_map(|_| bar(1).chain(bar(2))))
        .take(numbers.len())
        .collect();
    assert_eq!(numbers, expected);
    let marked = rig.events_of(KLANG_EVENT_MUSIC_MARKER);
    assert_eq!(marked[0].sample_time, start + beat(1) as u64);
    let loop_length = (beat(9) - beat(3)) as u64;
    for (pass, event) in marked[1..].iter().enumerate() {
        assert_eq!(
            (event.marker_id, event.bar, event.beat, event.user_data),
            (5, 1, 2, 42)
        );
        let expected = start + beat(5) as u64 + pass as u64 * loop_length;
        assert_eq!(event.sample_time, expected);
    }
    assert!(marked.len() > 6);
}

/// Stems that cancel each other show any misalignment, by a sample or a bit.
#[test]
fn stems_stay_aligned_to_the_bit() {
    let mut rig = Rig::new();
    let pcm = noise(1, 0.3, 50_000);
    let inverted: Vec<f32> = pcm.iter().map(|x| -x).collect();
    let stems = [rig.clip(&pcm), rig.clip(&inverted)];
    let mut track = desc(&stems);
    (track.loop_start_frame, track.loop_end_frame) = (1_111, 45_678);
    let track = rig.control.create_track(&track, &[]).unwrap();
    rig.control.transition(&change(track)).unwrap();
    rig.render(48_000 * 10);
    assert!(silent(&rig.left));
    // Fading one of them out leaves the other, and nothing else.
    rig.control
        .set_stem_gain(track, 1, 0.0, 200.0, KLANG_QUANTIZE_IMMEDIATE)
        .unwrap();
    rig.render(48_000);
    let from = 48_000 * 10 + 9_600 + 128;
    let count = 30_000;
    let expected: Vec<f32> = (from..from + count)
        .map(|at| pcm[1_111 + (at - 1_111) % (45_678 - 1_111)])
        .collect();
    same(rig.heard(from, count), &expected);
}

#[test]
fn a_dormant_segments_faders_survive_entry_and_reentry_but_not_slot_reuse() {
    let mut rig = Rig::with(|cfg| cfg.max_music_tracks = 2);
    let clip = rig.clip(&[0.25; 16_384]);
    let mut track = desc(&[clip]);
    track.stem_gain[0] = 0.;
    let home = rig.control.create_track(&track, &[]).unwrap();
    let other = rig.control.create_track(&track, &[]).unwrap();
    rig.control.transition(&change(home)).unwrap();
    // One update for both native tracks, as sent by the managed stem cache.
    for id in [home, other] {
        rig.control
            .set_stem_gain(id, 0, 0.5, 120., KLANG_QUANTIZE_IMMEDIATE)
            .unwrap();
    }
    rig.render(512);
    same(rig.heard(0, 256), &[0.125; 256]);
    for id in [other, home] {
        let from = rig.left.len();
        rig.control.transition(&change(id)).unwrap();
        rig.render(512);
        same(rig.heard(from + 64, 256), &[0.125; 256]);
    }
    rig.control.destroy_track(other).unwrap();
    rig.render(1024);
    let fresh = rig.control.create_track(&track, &[]).unwrap();
    assert_ne!(fresh, other);
    rig.control.transition(&change(fresh)).unwrap();
    rig.render(512);
    assert!(silent(&rig.left[rig.left.len() - 128..]));
}

#[test]
fn a_future_dormant_gain_does_not_replace_the_current_target_early() {
    let mut rig = Rig::new();
    let clip = rig.clip(&vec![0.25; BAR]);
    let home = rig.control.create_track(&desc(&[clip]), &[]).unwrap();
    let other = rig.control.create_track(&desc(&[clip]), &[]).unwrap();
    rig.control.transition(&change(home)).unwrap();
    rig.render(512);
    rig.control
        .set_stem_gain(other, 0, 0.5, 0., KLANG_QUANTIZE_IMMEDIATE)
        .unwrap();
    rig.control
        .set_stem_gain(other, 0, 0., 0., KLANG_QUANTIZE_NEXT_BEAT)
        .unwrap();
    rig.control.transition(&change(other)).unwrap();
    rig.render(BEAT + 512);
    same(rig.heard(1024, BEAT - 1024), &vec![0.125; BEAT - 1024]);
    assert!(silent(rig.heard(BEAT + 64, 128)));
}

#[test]
fn transitions_wait_for_the_bar_and_can_keep_the_position() {
    for sync in [0, 1] {
        let mut rig = Rig::new();
        // Each track tells its beats apart by level.
        let level = |track: usize, beat: usize| 0.1 * track as f32 + 0.01 * beat as f32;
        let make = |rig: &mut Rig, track: usize| {
            let mut pcm = vec![0.0; 4 * BAR];
            for beat in 0..16 {
                pcm[beat * BEAT] = level(track, beat);
            }
            let clip = rig.clip(&pcm);
            let mut desc = desc(&[clip]);
            desc.loop_end_frame = 4 * BAR as u64;
            rig.control.create_track(&desc, &[]).unwrap()
        };
        let (one, two) = (make(&mut rig, 1), make(&mut rig, 2));
        let stinger = rig.clip(&clicks(500, 0.7, [77]));
        rig.control.transition(&change(one)).unwrap();
        // In the middle of the second bar...
        rig.render(BAR + 2 * BEAT + 100);
        let next = KlangMusicTransition {
            quantize: KLANG_QUANTIZE_NEXT_BAR,
            stinger,
            stinger_gain: 1.0,
            sync_position: sync,
            ..change(two)
        };
        rig.control.transition(&next).unwrap();
        rig.render(4 * BAR);
        // ...the change waits for the third.
        let events = rig.events_of(KLANG_EVENT_MUSIC_TRANSITION);
        let at = 2 * BAR as u64;
        assert_eq!(events[1].sample_time, at);
        let heard = hits(&rig);
        let first = heard.iter().position(|(time, _)| *time >= at).unwrap();
        let near = |x: f32, y: f32| (x - y).abs() < 1e-3;
        for (index, (time, value)) in heard[..first].iter().enumerate() {
            assert_eq!(*time, (index * BEAT) as u64);
            assert!(near(*value, level(1, index)));
        }
        assert_eq!(heard[first + 1].0, at + 77);
        assert!(near(heard[first + 1].1, 0.7));
        let entry = if sync == 1 { 8 } else { 0 };
        let mut later = heard[first..].to_vec();
        later.remove(1);
        for (index, (time, value)) in later.iter().enumerate() {
            assert_eq!(*time, at + (index * BEAT) as u64);
            // An entry inside the recording starts behind a 1 ms ramp, and what was playing takes
            // 1 ms to leave, the first of 48 steps with this very sample.
            let ramped = index == 0 && sync == 1;
            let leaving = if index == 0 {
                level(1, 8) * 47.0 / 48.0
            } else {
                0.0
            };
            let expected = level(2, (entry + index) % 16) + leaving;
            assert!(
                ramped || near(*value, expected),
                "sync {sync}, {index}: {value}"
            );
        }
        let position = rig.control.music_position();
        assert_eq!((position.track, position.running), (two, 1));
        assert_eq!(position.next_bar_sample % BAR as u64, 0);
    }
}

#[test]
fn an_exit_marker_and_an_entry_marker_are_met_exactly() {
    let mut rig = Rig::new();
    let marker = |frame, marker_id| KlangMusicMarker {
        frame,
        marker_id,
        flags: 0,
    };
    let from = rig.clip(&vec![0.25; 2 * BAR]);
    let to = rig.clip(&noise(3, 0.3, 2 * BAR));
    let with = |stem, markers: &[KlangMusicMarker]| KlangMusicTrackDesc {
        marker_count: markers.len() as u32,
        ..desc(&[stem])
    };
    let exits = [marker(10_000, 1), marker(33_333, 2)];
    let from = rig
        .control
        .create_track(&with(from, &exits), &exits)
        .unwrap();
    let entries = [marker(5_555, 9)];
    let into = rig
        .control
        .create_track(&with(to, &entries), &entries)
        .unwrap();
    rig.control.transition(&change(from)).unwrap();
    rig.render(512);
    let next = KlangMusicTransition {
        quantize: KLANG_QUANTIZE_NEXT_MARKER,
        exit_marker: 2,
        entry_marker: 9,
        ..change(into)
    };
    assert_eq!(
        rig.control.transition(&KlangMusicTransition {
            entry_marker: 8,
            ..next
        }),
        Err(KlangStatus::InvalidArgument)
    );
    rig.control.transition(&next).unwrap();
    rig.render(48_000);
    let events = rig.events_of(KLANG_EVENT_MUSIC_TRANSITION);
    assert_eq!(events[1].sample_time, 33_333);
    assert!(rig.heard(0, 33_333).iter().all(|x| *x == 0.25));
    let pcm = noise(3, 0.3, 2 * BAR);
    same(rig.heard(33_333 + 64, 5_000), &pcm[5_555 + 64..][..5_000]);
}

#[test]
fn music_ends_by_itself_or_on_request_and_gives_the_clock_back() {
    let mut rig = Rig::new();
    let clip = rig.clip(&vec![0.25; 20_000]);
    let track = rig.control.create_track(&desc(&[clip]), &[]).unwrap();
    let free = KlangMusicClockDesc {
        bpm: 120.0,
        beats_per_bar: 4,
        beat_unit: 4,
        subdivisions: 1,
        ..Default::default()
    };
    rig.control.transition(&change(track)).unwrap();
    // Not even rendered yet, but on its way.
    assert_eq!(
        rig.control.set_clock(Some(&free)),
        KlangStatus::InvalidState
    );
    rig.render(9_600);
    assert_eq!(
        rig.control.set_clock(Some(&free)),
        KlangStatus::InvalidState
    );
    rig.render(19_200);
    assert_eq!(rig.control.music_position().running, 0);
    assert!(silent(&rig.left[rig.latency + 20_000..]));
    assert_eq!(rig.control.set_clock(Some(&free)), KlangStatus::Ok);
    rig.render(512);
    assert_eq!(rig.control.music_position().running, 1);

    // A one-shot on the next beat of the free clock.
    let play = KlangVoiceCommand {
        quantize: KLANG_QUANTIZE_NEXT_BEAT,
        ..command(clip)
    };
    let origin = 28_800;
    rig.control.play(&play, None).unwrap();
    rig.render(48_000);
    let started = rig.events_of(KLANG_EVENT_VOICE_STARTED);
    assert_eq!(started[0].sample_time, origin + 24_000);

    // Stopping fades, and destroying a track that plays is safe.
    for stop in [true, false] {
        rig.control.transition(&change(track)).unwrap();
        rig.render(2_048);
        if stop {
            let stop = KlangMusicTransition {
                fade_out_ms: 10.0,
                ..change(0)
            };
            rig.control.transition(&stop).unwrap();
        } else {
            rig.control.destroy_track(track).unwrap();
        }
        rig.render(2_048);
        assert_eq!(rig.control.music_position().running, 0);
        assert!(silent(&rig.left[rig.left.len() - 500..]));
    }
    // The clip under a playing track can go as well.
    let track = rig.control.create_track(&desc(&[clip]), &[]).unwrap();
    rig.control.transition(&change(track)).unwrap();
    rig.render(2_048);
    rig.control.destroy_clip(clip).unwrap();
    rig.render(2_048);
    assert_eq!(rig.events_of(KLANG_EVENT_CLIP_RELEASED).len(), 1);
    assert!(silent(&rig.left[rig.left.len() - 500..]));
}

#[test]
fn malformed_tracks_are_refused() {
    let mut rig = Rig::new();
    let (long, short) = (rig.clip(&[0.1; 9_000]), rig.clip(&[0.1; 8_000]));
    let good = desc(&[long]);
    let marker = |frame, marker_id| KlangMusicMarker {
        frame,
        marker_id,
        flags: 0,
    };
    let bad = [
        desc(&[]),
        desc(&[long, short]),
        KlangMusicTrackDesc {
            bpm: f64::NAN,
            ..good
        },
        KlangMusicTrackDesc { bus: 20, ..good },
        KlangMusicTrackDesc {
            loop_start_frame: u64::MAX,
            loop_end_frame: 300,
            ..good
        },
        KlangMusicTrackDesc {
            loop_start_frame: 1,
            loop_end_frame: 256,
            ..good
        },
        KlangMusicTrackDesc {
            loop_end_frame: 9_001,
            ..good
        },
        KlangMusicTrackDesc {
            stem_gain: [f32::NAN; 8],
            ..good
        },
    ];
    for desc in bad {
        assert_eq!(
            rig.control.create_track(&desc, &[]),
            Err(KlangStatus::InvalidArgument),
            "{desc:?}"
        );
    }
    let stale = desc(&[long ^ 1 << 40]);
    assert_eq!(
        rig.control.create_track(&stale, &[]),
        Err(KlangStatus::InvalidHandle)
    );
    let unsorted = [marker(500, 1), marker(400, 2)];
    let two = KlangMusicTrackDesc {
        marker_count: 2,
        ..good
    };
    assert_eq!(
        rig.control.create_track(&two, &unsorted),
        Err(KlangStatus::InvalidArgument)
    );
    rig.control.create_track(&good, &[]).unwrap();
}
