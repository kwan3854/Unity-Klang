//! SPEC 04 N10. Run the real-time gate in release, alone on the machine.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use klang_bake::encode::Audio;
use klang_bench::{AudioReport, CountingAllocator, heap_operations};
use klang_codec::{Decoder, Format, adpcm};
use klang_core::{
    abi::*,
    clip::ClipData,
    defaults,
    engine::{self, Controller, Renderer},
    worker::{Bytes, Provider, Reader},
};
use std::{
    io::{self, Cursor, Read, Seek, SeekFrom},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator;
const RATE: usize = 48000;
fn audio(frames: usize) -> Audio {
    let pcm = (0..frames)
        .flat_map(|i| {
            let t = i as f64 / RATE as f64;
            let wave = |f: f64| (0.17 * (std::f64::consts::TAU * f * t).sin()) as f32;
            [wave(311.) + wave(817.), wave(223.) + wave(2401.)]
        })
        .collect();
    Audio {
        pcm,
        rate: RATE as u32,
        channels: 2,
    }
}
fn setup(max_streams: u32) -> (Controller, Renderer) {
    let (mut c, r) = engine::create(&engine::default_config()).unwrap();
    let off = c.info().memory_bytes;
    let config = KlangStreamingConfig {
        max_streams,
        ring_frames: 1 << 14,
        ..defaults::streaming()
    };
    c.feature(|f, d| f.media.configure(&config, d)).unwrap();
    let memory = c.info().memory_bytes - off;
    let base = memory - u64::from(max_streams) * 131072;
    println!(
        "unused engine {off} B, worker {base} B, {max_streams} rings {} B",
        memory - base
    );
    assert!(base <= 131072);
    (c, r)
}
fn desc(storage: u32, frames: usize, i: u64) -> KlangEncodedClipDesc {
    KlangEncodedClipDesc {
        struct_size: size_of::<KlangEncodedClipDesc>() as u32,
        storage,
        frame_count: frames as u64,
        channels: 2,
        sample_rate: 48000,
        rms_db: -18.,
        user_data: i,
        ..Default::default()
    }
}
fn wait(c: &mut Controller, kind: u32, mut n: usize) {
    let t = Instant::now();
    while n > 0 {
        c.update();
        let mut events = [KlangEvent::default(); 128];
        {
            let count = c.poll_events(&mut events);
            for e in &events[..count] {
                if e.kind == kind {
                    assert_eq!(e.detail, 0, "{e:?}");
                    n -= 1;
                }
            }
        }
        assert!(t.elapsed().as_secs() < 30, "{n} outstanding");
        thread::sleep(Duration::from_millis(1));
    }
}
// Independent IMA reference. Keep the standard step table here so a change to
// the production decoder cannot change the expected answer as well.
fn reference(block: &[u8]) -> [i16; 505] {
    const STEPS: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60,
        66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
        408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878,
        2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845,
        8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086,
        29794, 32767,
    ];
    let mut out = [0i16; 505];
    out[0] = i16::from_le_bytes([block[0], block[1]]);
    let mut index = i32::from(block[2]);
    for n in 0..504 {
        let code = (block[4 + n / 2] >> (4 * (n % 2))) & 15;
        let step = STEPS[index as usize];
        let magnitude = code & 7;
        let mut delta = step / 8;
        for bit in 0..3 {
            if magnitude & (1 << bit) != 0 {
                delta += step / (4 >> bit);
            }
        }
        let next = i32::from(out[n]) + if code >= 8 { -delta } else { delta };
        out[n + 1] = next.clamp(-32768, 32767) as i16;
        index = (index + [-1, -1, -1, -1, 2, 4, 6, 8][usize::from(magnitude)]).clamp(0, 88);
    }
    out
}

#[test]
fn n10_1a_all_ima_indices_and_packing_positions() {
    let mut decoded = [0; adpcm::FRAMES];
    for index in 0..=88 {
        for code in 0..16 {
            for predictor in [i16::MIN, 0, i16::MAX] {
                for high in [false, true] {
                    let mut block = [0u8; 256];
                    block[..2].copy_from_slice(&predictor.to_le_bytes());
                    // The low nibble sets up the requested index for the high nibble.
                    (block[2], block[4]) = match (high, index) {
                        (false, _) => (index, code),
                        (true, 88) => (86, 4 | code << 4),
                        (true, _) => (index + 1, code << 4),
                    };
                    assert!(adpcm::decode(&block, &mut decoded));
                    assert_eq!(decoded, reference(&block));
                }
            }
        }
    }
    assert!(!adpcm::decode(&[0; 255], &mut decoded));
    assert!(!adpcm::decode(&[0; 257], &mut decoded));
    for (index, reserved) in [(89, 0), (255, 0), (0, 1)] {
        let mut block = [0; 256];
        (block[2], block[3]) = (index, reserved);
        assert!(!adpcm::decode(&block, &mut decoded));
    }
    println!("N10.1a 89 initial indices × 16 codes × 2 packing positions × 3 predictors bit-exact");
}

fn measured_adpcm(audio: &Audio) -> f64 {
    let (bytes, reported) = audio.adpcm().unwrap();
    let frames = audio.pcm.len() / audio.channels;
    assert!(adpcm::validate(&bytes, frames as u64, audio.channels));
    let (mut energy, mut noise) = (0., 0.);
    for (i, block) in bytes.as_chunks::<256>().0.iter().enumerate() {
        let expected = reference(block);
        let mut decoded = [0; 505];
        assert!(adpcm::decode(block, &mut decoded));
        assert_eq!(decoded, expected);
        let start = (i / audio.channels) * 505 * audio.channels + i % audio.channels;
        for (&x, y) in audio.pcm[start..]
            .iter()
            .step_by(audio.channels)
            .zip(expected)
        {
            assert!(x.is_finite());
            energy += f64::from(x).powi(2);
            noise += (f64::from(x) - f64::from(y) / 32768.).powi(2);
        }
    }
    if noise == 0. {
        return f64::INFINITY;
    }
    assert!(energy > 0.);
    let snr = 10. * (energy / noise).log10();
    assert!((snr - reported).abs() < 1e-9);
    snr
}

#[test]
#[cfg_attr(debug_assertions, ignore = "full corpus quality is a release gate")]
fn n10_1_playground() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio");
    let mut scores = Vec::new();
    let (mut direct, mut fallback, mut kept) = (0, 0, 0);
    let mut minimum = f64::INFINITY;
    let mut files: Vec<_> = folder
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .collect();
    files.sort();
    for path in files {
        let x = Audio::wav(&std::fs::read(&path).unwrap()).unwrap();
        let left = Audio {
            channels: 1,
            rate: x.rate,
            pcm: x
                .pcm
                .iter()
                .copied()
                .step_by(x.channels)
                .take(3 * x.rate as usize)
                .collect(),
        };
        let raw = measured_adpcm(&left);
        if raw < 25. {
            println!(
                "N10.1b below 25 dB: {} {raw:.6}",
                path.file_name().unwrap().to_string_lossy()
            );
        }
        scores.push(raw);
        // Full-length, all-channel source-domain policy. The EditMode corpus
        // gate separately inspects the actual Auto bank rows, payloads and warnings.
        let frames = x.pcm.len() / x.channels;
        assert!(frames <= 10 * x.rate as usize);
        let effective = if frames * 2 <= x.rate as usize {
            direct += 1;
            f64::INFINITY
        } else {
            let candidate = measured_adpcm(&x);
            if candidate < 25. {
                fallback += 1;
                f64::INFINITY
            } else {
                kept += 1;
                candidate
            }
        };
        assert!(effective >= 25.);
        minimum = minimum.min(effective);
    }
    scores.sort_by(f64::total_cmp);
    assert_eq!(scores.len(), 57);
    println!(
        "N10.1b raw ADPCM min {:.6}, median {:.6}, max {:.6} dB, {} below 25 dB",
        scores[0],
        scores[28],
        scores[56],
        scores.iter().filter(|&&s| s < 25.).count()
    );
    println!(
        "N10.1c Auto effective min {minimum:.6} dB, direct PCM {direct}, fallback PCM {fallback}, retained ADPCM {kept}"
    );
    assert!(scores.iter().all(|s| s.is_finite()) && scores[28] >= 30.);
    assert_eq!((direct, fallback, kept), (28, 7, 22));
    assert!(minimum.is_finite() && minimum >= 25.);
}
fn render(c: &mut Controller, r: &mut Renderer, quantum: &mut [f32]) {
    let before = heap_operations();
    r.render_interleaved(quantum, 2);
    assert_eq!(heap_operations(), before);
    c.update();
}

fn music_track(id: u64, count: u32) -> KlangMusicTrackDesc {
    KlangMusicTrackDesc {
        struct_size: size_of::<KlangMusicTrackDesc>() as u32,
        stem_count: count,
        stems: [id; 8],
        stem_gain: [1.; 8],
        bus: KLANG_BUS_MUSIC,
        bpm: 120.,
        beats_per_bar: 2,
        beat_unit: 4,
        subdivisions: 1,
        ..Default::default()
    }
}

#[test]
fn insufficient_music_rings_release_the_reservation_without_a_false_start() {
    let (mut c, mut r) = setup(1);
    let bytes = audio(RATE).encode(Format::Vorbis, 128, 16).unwrap();
    let clip = c
        .feature(|f, d| {
            f.media.create(
                &desc(KLANG_STORAGE_VORBIS_STREAM, RATE, 1),
                Bytes::Memory(&bytes),
                d,
            )
        })
        .unwrap();
    wait(&mut c, KLANG_EVENT_CLIP_READY, 1);
    let pair = c.create_track(&music_track(clip, 2), &[]).unwrap();
    let single = c.create_track(&music_track(clip, 1), &[]).unwrap();
    let start = |track| KlangMusicTransition {
        track,
        ..Default::default()
    };
    c.transition(&start(pair)).unwrap();
    let mut block = [0.; 512];
    for _ in 0..200 {
        render(&mut c, &mut r, &mut block);
        assert_eq!(c.music_position().running, 0);
        assert!(block.iter().all(|&s| s == 0.));
    }
    assert_eq!(c.feature(|_, d| d.all_stats().audio.rings.active), 0);
    c.transition(&start(single)).unwrap();
    render(&mut c, &mut r, &mut block);
    assert_eq!(c.music_position().track, single);
    assert!(block.iter().any(|s| s.abs() > 0.01));
    let mut events = [KlangEvent::default(); 32];
    let count = c.poll_events(&mut events);
    assert_eq!(
        events[..count]
            .iter()
            .filter(|e| e.kind == KLANG_EVENT_MUSIC_TRANSITION)
            .map(|e| e.track)
            .collect::<Vec<_>>(),
        [single]
    );
}

/// Allow head loading but hold subsequent opens on the worker while closed.
/// No sleeps or I/O in the render call.
#[derive(Debug)]
struct Gate {
    bytes: Arc<[u8]>,
    closed: AtomicBool,
}
impl Provider for Gate {
    fn open(&self) -> io::Result<Box<dyn Reader>> {
        let start = Instant::now();
        while self.closed.load(Ordering::Acquire) {
            if start.elapsed().as_secs() >= 5 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(1));
        }
        Ok(Box::new(Cursor::new(self.bytes.clone())))
    }
}

#[test]
fn late_music_readers_keep_the_old_grid_then_enter_at_the_next_beat() {
    let n = 2 * RATE;
    let bytes = audio(n).encode(Format::Vorbis, 128, 17).unwrap();
    let mut reference = vec![0.; n * 2];
    let mut decoder = Decoder::open(Cursor::new(&bytes)).unwrap();
    assert_eq!(decoder.read(&mut reference).unwrap(), n);
    let gate = Arc::new(Gate {
        bytes: bytes.into(),
        closed: AtomicBool::new(false),
    });
    let provider: Arc<dyn Provider> = gate.clone();
    let (mut c, mut r) = setup(2);
    let latency = c.info().latency_frames as usize;
    let stream = c
        .feature(|f, d| {
            f.media.create(
                &desc(KLANG_STORAGE_VORBIS_STREAM, n, 1),
                Bytes::Provider(&provider),
                d,
            )
        })
        .unwrap();
    wait(&mut c, KLANG_EVENT_CLIP_READY, 1);
    gate.closed.store(true, Ordering::Release);
    let flat = adpcm::encode(&vec![8192; n * 2], 2).unwrap();
    let old = c
        .feature(|f, d| {
            f.media.create(
                &desc(KLANG_STORAGE_ADPCM_RAM, n, 2),
                Bytes::Memory(&flat),
                d,
            )
        })
        .unwrap();
    let a = c.create_track(&music_track(old, 1), &[]).unwrap();
    let b = c.create_track(&music_track(stream, 2), &[]).unwrap();
    c.transition(&KlangMusicTransition {
        track: a,
        ..Default::default()
    })
    .unwrap();
    let mut pcm = vec![0.; 2 * 59_392];
    render(&mut c, &mut r, &mut pcm[..512]);
    c.transition(&KlangMusicTransition {
        track: b,
        sync_position: 1,
        quantize: KLANG_QUANTIZE_NEXT_BEAT,
        fade_in_ms: 85.,
        fade_out_ms: 85.,
        ..Default::default()
    })
    .unwrap();
    c.set_stem_gain(b, 0, 0.5, 0., KLANG_QUANTIZE_IMMEDIATE)
        .unwrap();
    c.set_stem_gain(b, 1, 0., 0., KLANG_QUANTIZE_IMMEDIATE)
        .unwrap();
    for block in pcm[512..2 * 24_576].chunks_mut(512) {
        render(&mut c, &mut r, block);
    }
    gate.closed.store(false, Ordering::Release);
    assert_eq!(c.music_position().track, a);
    for block in pcm[2 * 24_576..2 * 54_016].chunks_mut(512) {
        render(&mut c, &mut r, block);
        thread::sleep(Duration::from_millis(1));
    }
    // Raising a muted fader outside the head cache must not drop the deck.
    c.set_stem_gain(b, 1, 0.25, 0., KLANG_QUANTIZE_IMMEDIATE)
        .unwrap();
    for block in pcm[2 * 54_016..].chunks_mut(512) {
        render(&mut c, &mut r, block);
    }
    let mut events = [KlangEvent::default(); 64];
    let count = c.poll_events(&mut events);
    let times: Vec<_> = events[..count]
        .iter()
        .filter(|e| e.kind == KLANG_EVENT_MUSIC_TRANSITION)
        .map(|e| (e.track, e.sample_time))
        .collect();
    assert_eq!(times, [(a, 0), (b, RATE as u64)]);
    let heard = &pcm[2 * latency..];
    assert!(heard[..2 * RATE].iter().all(|&v| v == 0.25));
    for i in RATE..59_000 {
        let x = ((i - RATE + 1) as f32 / 4080.).min(1.) * std::f32::consts::FRAC_PI_2;
        let gain = 0.5 + 0.25 * ((i + 1).saturating_sub(54_016) as f32 / 64.).min(1.);
        for k in [2 * i, 2 * i + 1] {
            let expected = 0.25 * x.cos() + gain * x.sin() * reference[k];
            assert!(
                (heard[k] - expected).abs() < 5e-6,
                "at {i}: {} vs {expected}",
                heard[k]
            );
        }
    }
    assert_eq!(c.feature(|_, d| d.all_stats().audio.rings.underruns), 0);
}

/// A disk that needs 25 ms for every 16 KiB it has not read since the file was opened.
/// The time passes in audio: the read returns once the renderer has played that much,
/// so neither the machine nor its load has a say in who runs dry.
#[derive(Debug)]
struct SlowDisk {
    bytes: Arc<[u8]>,
    slow: AtomicBool,
    reads: AtomicUsize,
    playback: Mutex<Option<(Renderer, Vec<f32>)>>,
}
impl SlowDisk {
    fn play(&self, frames: usize) {
        if let Some((r, pcm)) = self.playback.lock().unwrap().as_mut() {
            for _ in 0..frames.div_ceil(256) {
                let mut block = [0.; 512];
                let before = heap_operations();
                r.render_interleaved(&mut block, 2);
                assert_eq!(heap_operations(), before);
                pcm.extend(block);
            }
        }
    }
}
#[derive(Debug)]
struct SlowProvider(Arc<SlowDisk>);
impl Provider for SlowProvider {
    fn open(&self) -> io::Result<Box<dyn Reader>> {
        struct File(Arc<SlowDisk>, u64, std::collections::HashSet<u64>);
        impl Read for File {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let left = &self.0.bytes[(self.1 as usize).min(self.0.bytes.len())..];
                let n = left
                    .len()
                    .min(out.len())
                    .min(16384 - self.1 as usize % 16384);
                out[..n].copy_from_slice(&left[..n]);
                if n > 0 && self.2.insert(self.1 / 16384) && self.0.slow.load(Ordering::Acquire) {
                    self.0.reads.fetch_add(1, Ordering::AcqRel);
                    self.0.play(RATE / 40);
                }
                self.1 += n as u64;
                Ok(n)
            }
        }
        impl Seek for File {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                self.1 = match to {
                    SeekFrom::Start(p) => p,
                    SeekFrom::Current(d) => self.1.wrapping_add_signed(d),
                    SeekFrom::End(d) => (self.0.bytes.len() as u64).wrapping_add_signed(d),
                };
                Ok(self.1)
            }
        }
        Ok(Box::new(File(self.0.clone(), 0, Default::default())))
    }
}

#[test]
fn a_deck_filled_ahead_never_costs_the_playing_deck_its_refill() {
    const START: usize = 40 * RATE;
    let n = 48 * RATE;
    let bytes: Arc<[u8]> = audio(n).encode(Format::Vorbis, 128, 18).unwrap().into();
    let mut reference = vec![0.; n * 2];
    let mut decoder = Decoder::open(Cursor::new(&bytes)).unwrap();
    assert_eq!(decoder.read(&mut reference).unwrap(), n);
    let (mut c, r) = setup(4);
    let latency = c.info().latency_frames as usize;
    let disk = Arc::new(SlowDisk {
        bytes: bytes.clone(),
        slow: false.into(),
        reads: 0.into(),
        playback: Mutex::new(Some((r, Vec::new()))),
    });
    let provider: Arc<dyn Provider> = Arc::new(SlowProvider(disk.clone()));
    let clips = [Bytes::Memory(&bytes), Bytes::Provider(&provider)].map(|source| {
        c.feature(|f, d| {
            f.media
                .create(&desc(KLANG_STORAGE_VORBIS_STREAM, n, 1), source, d)
        })
        .unwrap()
    });
    wait(&mut c, KLANG_EVENT_CLIP_READY, 2);
    // The new deck has its own gain, so a sample tells which one it comes from.
    let marker = [KlangMusicMarker {
        frame: START as u64,
        marker_id: 1,
        ..Default::default()
    }];
    let [a, b] = [(clips[0], 0.5), (clips[1], 0.25)].map(|(clip, gain)| {
        let mut track = music_track(clip, 2);
        track.stem_gain = [gain; 8];
        c.create_track(&track, &marker).unwrap()
    });
    c.transition(&KlangMusicTransition {
        track: a,
        entry_marker: 1,
        ..Default::default()
    })
    .unwrap();
    // One block of 5 ms whenever the worker had 10 ms without a read: it is never short of time.
    let step = |c: &mut Controller| {
        let mut seen = usize::MAX;
        while seen != disk.reads.load(Ordering::Acquire) {
            seen = disk.reads.load(Ordering::Acquire);
            thread::sleep(Duration::from_millis(10));
        }
        disk.play(256);
        c.update();
    };
    for _ in 0..60 {
        step(&mut c);
    }
    // Everything up to here is known. Now the disk has a long way to the same position.
    c.feature(|_, d| assert_eq!(d.all_stats().audio.rings.underruns, 0));
    disk.slow.store(true, Ordering::Release);
    c.transition(&KlangMusicTransition {
        track: b,
        sync_position: 1,
        quantize: KLANG_QUANTIZE_NEXT_BEAT,
        ..Default::default()
    })
    .unwrap();
    for _ in 0..200 {
        step(&mut c);
        if c.music_position().track == b {
            break;
        }
    }
    for _ in 0..20 {
        step(&mut c);
    }
    // More than the 341 ms a full ring holds, before the first frame of either stem.
    assert!(disk.reads.load(Ordering::Acquire) > 14, "a long way");
    let (_, pcm) = disk.playback.lock().unwrap().take().unwrap();
    let mut events = [KlangEvent::default(); 64];
    let count = c.poll_events(&mut events);
    let starts: Vec<_> = events[..count]
        .iter()
        .filter(|e| e.kind == KLANG_EVENT_MUSIC_TRANSITION)
        .map(|e| (e.track, e.sample_time as usize))
        .collect();
    assert_eq!(starts.iter().map(|s| s.0).collect::<Vec<_>>(), [a, b]);
    let (first, entry) = (starts[0].1, starts[1].1);
    assert_eq!((entry - first) % (RATE / 2), 0, "enters on a beat");
    assert_eq!(c.feature(|_, d| d.all_stats().audio.rings.underruns), 0);
    // Sample by sample: the old deck until the beat, then the new one at the same position.
    // Each start has a ramp of 1 ms.
    for (i, heard) in pcm[2 * (first + latency)..].iter().enumerate() {
        let at = first + i / 2;
        if at < first + 48 || (entry..entry + 48).contains(&at) {
            continue;
        }
        let gain = if at < entry { 1. } else { 0.5 };
        let expected = gain * reference[2 * START + i];
        assert!(
            (heard - expected).abs() < 5e-6,
            "{heard} for {expected} at {}",
            i / 2
        );
    }
}

#[test]
fn a_transition_outlasts_a_disk_that_is_late_by_seconds() {
    let n = 6 * RATE;
    let bytes = audio(n).encode(Format::Vorbis, 128, 19).unwrap();
    let (mut c, mut r) = setup(1);
    let gate = Arc::new(Gate {
        bytes: bytes.into(),
        closed: AtomicBool::new(false),
    });
    let provider: Arc<dyn Provider> = gate.clone();
    let flat = adpcm::encode(&vec![8192; n * 2], 2).unwrap();
    let mut create = |storage, id, bytes| {
        c.feature(|f, d| f.media.create(&desc(storage, n, id), bytes, d))
            .unwrap()
    };
    let old = create(KLANG_STORAGE_ADPCM_RAM, 1, Bytes::Memory(&flat));
    let new = create(KLANG_STORAGE_VORBIS_STREAM, 2, Bytes::Provider(&provider));
    wait(&mut c, KLANG_EVENT_CLIP_READY, 1);
    gate.closed.store(true, Ordering::Release);
    let [a, b] = [old, new].map(|clip| c.create_track(&music_track(clip, 1), &[]).unwrap());
    let mut block = [0.; 512];
    let go = |track, quantize, sync_position| KlangMusicTransition {
        track,
        quantize,
        sync_position,
        ..Default::default()
    };
    c.transition(&go(a, KLANG_QUANTIZE_IMMEDIATE, 0)).unwrap();
    render(&mut c, &mut r, &mut block);
    c.transition(&go(b, KLANG_QUANTIZE_NEXT_BEAT, 1)).unwrap();
    for _ in 0..3 * RATE / 256 {
        render(&mut c, &mut r, &mut block);
        assert_eq!(c.music_position().track, a);
        assert!(block[2 * 256 - 1] == 0.25, "the old deck plays on");
    }
    gate.closed.store(false, Ordering::Release);
    let mut blocks = 0;
    while c.music_position().track != b {
        render(&mut c, &mut r, &mut block);
        blocks += 1;
        assert!(blocks < 2 * RATE / 256, "dropped");
        thread::sleep(Duration::from_millis(5));
    }
    let mut events = [KlangEvent::default(); 64];
    let count = c.poll_events(&mut events);
    let entry = events[..count]
        .iter()
        .find(|e| e.kind == KLANG_EVENT_MUSIC_TRANSITION && e.track == b);
    assert_eq!(
        entry.unwrap().sample_time % (RATE as u64 / 2),
        0,
        "on a beat"
    );
    assert_eq!(c.feature(|_, d| d.all_stats().audio.rings.underruns), 0);
}

#[test]
fn the_first_stream_plays_on_while_the_control_thread_is_busy() {
    let n = 2 * RATE;
    let bytes = audio(n).encode(Format::Vorbis, 128, 20).unwrap();
    let (mut c, mut r) = setup(1);
    let clip = c
        .feature(|f, d| {
            f.media.create(
                &desc(KLANG_STORAGE_VORBIS_STREAM, n, 1),
                Bytes::Memory(&bytes),
                d,
            )
        })
        .unwrap();
    wait(&mut c, KLANG_EVENT_CLIP_READY, 1);
    let track = c.create_track(&music_track(clip, 1), &[]).unwrap();
    let mut block = [0.; 512];
    // The worker has gone to rest by then.
    for _ in 0..20 {
        render(&mut c, &mut r, &mut block);
        thread::sleep(Duration::from_millis(5));
    }
    c.transition(&KlangMusicTransition {
        track,
        ..Default::default()
    })
    .unwrap();
    // No update for the next second, as in a scene load.
    for _ in 0..RATE / 256 {
        let before = heap_operations();
        r.render_interleaved(&mut block, 2);
        assert_eq!(heap_operations(), before);
        thread::sleep(Duration::from_millis(6));
    }
    c.update();
    assert_eq!(c.music_position().track, track);
    assert_eq!(c.feature(|_, d| d.all_stats().audio.rings.underruns), 0);
    assert!(block.iter().any(|s| s.abs() > 0.01));
}

#[test]
fn n10_3_loops() {
    let frames = 48000;
    let x = audio(frames);
    for storage in 1..=3 {
        let mut d = desc(storage, frames, 987);
        d.loop_start_frame = 12637;
        d.loop_end_frame = 12774;
        let mut reference = vec![0.; frames * 2];
        let bytes = if storage == KLANG_STORAGE_ADPCM_RAM {
            let bytes = x.adpcm().unwrap().0;
            for (i, block) in bytes.as_chunks::<256>().0.iter().enumerate() {
                let mut decoded = [0; 505];
                assert!(adpcm::decode(block, &mut decoded));
                for (v, s) in reference[i / 2 * 1010 + i % 2..]
                    .iter_mut()
                    .step_by(2)
                    .zip(decoded)
                {
                    *v = f32::from(s) / 32768.;
                }
            }
            bytes
        } else {
            let format = if storage == 2 {
                Format::Vorbis
            } else {
                Format::Opus
            };
            let bytes = x.encode(format, 128, 456).unwrap();
            let mut decoder = Decoder::open(Cursor::new(&bytes)).unwrap();
            assert_eq!(decoder.read(&mut reference).unwrap(), frames);
            bytes
        };
        let (mut c, mut r) = setup(1);
        let id = c
            .feature(|f, desk| f.media.create(&d, Bytes::Memory(&bytes), desk))
            .unwrap();
        if storage != 1 {
            wait(&mut c, KLANG_EVENT_CLIP_READY, 1);
        }
        let (mut original, mut renderer) = engine::create(&engine::default_config()).unwrap();
        let pcm = KlangClipDesc {
            struct_size: size_of::<KlangClipDesc>() as u32,
            format: KLANG_FORMAT_F32,
            channels: 2,
            sample_rate: 48000,
            frame_count: d.frame_count,
            loop_start_frame: d.loop_start_frame,
            loop_end_frame: d.loop_end_frame,
            ..Default::default()
        };
        // SAFETY: complete stereo slice, copied in build.
        let clip = unsafe { ClipData::build(&pcm, reference.as_ptr().cast()) }.unwrap();
        let source = original.add_clip(Box::new(clip)).unwrap();
        let cmd = KlangVoiceCommand {
            source,
            loop_count: 1000,
            ..defaults::voice_command()
        };
        original.play(&cmd, None).unwrap();
        c.play(&KlangVoiceCommand { source: id, ..cmd }, None)
            .unwrap();
        let mut error = 0f32;
        let mut audible = 0f32;
        for i in 0..740 {
            let mut a = [0.; 512];
            let mut b = [0.; 512];
            render(&mut c, &mut r, &mut a);
            render(&mut original, &mut renderer, &mut b);
            for (actual, want) in a.into_iter().zip(b) {
                error = error.max((actual - want).abs());
                audible = audible.max(actual.abs());
            }
            if i % 8 == 0 && storage != 1 {
                thread::sleep(Duration::from_millis(4));
            }
        }
        println!("N10.3 storage {storage} 1000 passes peak error {error}, signal {audible}");
        assert!(audible > 0.01 && error <= if storage == 3 { 0.001 } else { 0. });
    }
}
#[test]
fn failure_is_local_and_a_live_loan_survives_retirement() {
    let (mut c, mut r) = setup(1);
    let d = desc(3, 25000, 1234);
    let path = "/klang/no/such/file";
    let bad = c
        .feature(|f, desk| {
            f.media.create(
                &d,
                Bytes::File {
                    path,
                    offset: 0,
                    length: 0,
                },
                desk,
            )
        })
        .unwrap();
    let mut ev = [KlangEvent::default(); 8];
    let start = Instant::now();
    loop {
        c.update();
        let n = c.poll_events(&mut ev);
        if ev[..n]
            .iter()
            .any(|e| e.kind == KLANG_EVENT_CLIP_READY && e.detail > 0)
        {
            break;
        }
        assert!(start.elapsed().as_secs() < 3);
    }
    c.destroy_clip(bad).unwrap();
    let data = audio(25000).encode(Format::Opus, 128, 12).unwrap();
    // SAFETY: data is retained until CLIP_RELEASED below.
    let loan = unsafe { klang_core::worker::Borrow::new(&data) };
    let id = c
        .feature(|f, desk| f.media.create(&d, Bytes::Borrowed(loan), desk))
        .unwrap();
    c.destroy_clip(id).unwrap();
    for _ in 0..8 {
        render(&mut c, &mut r, &mut [0.; 512]);
    }
    wait(&mut c, KLANG_EVENT_CLIP_RELEASED, 2);
    drop(data);
}

struct Fixture {
    path: String,
    frames: usize,
}
impl Fixture {
    fn new(format: Format, frames: usize, label: &str) -> Self {
        let bytes = audio(frames).encode(format, 128, 12).unwrap();
        let path = std::env::temp_dir()
            .join(format!("n10-{label}-{}-{format:?}.ogg", std::process::id()))
            .to_str()
            .unwrap()
            .to_owned();
        std::fs::write(&path, bytes).unwrap();
        Self { path, frames }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "real file size and performance are release gates"
)]
fn n10_5_three_minute_files() {
    let file = Fixture::new(Format::Vorbis, 180 * RATE, "memory");
    let (mut c, _r) = setup(10);
    for i in 0..10 {
        let d = desc(2, file.frames, i);
        c.feature(|f, desk| {
            f.media.create(
                &d,
                Bytes::File {
                    path: &file.path,
                    offset: 0,
                    length: 0,
                },
                desk,
            )
        })
        .unwrap();
    }
    wait(&mut c, KLANG_EVENT_CLIP_READY, 10);
    let stats = c.feature(|_, desk| desk.stats.media);
    println!("N10.5 ten 180 s stereo files {stats:?}");
    assert!(stats.media_bytes <= 5_000_000 && stats.bytes_read > 0);
}
#[derive(Debug)]
struct Delayed {
    path: String,
    reads: Arc<AtomicUsize>,
}
impl Provider for Delayed {
    fn open(&self) -> io::Result<Box<dyn Reader>> {
        let file = std::fs::File::open(&self.path)?;
        Ok(Box::new(io::BufReader::with_capacity(
            65536,
            SlowFile(file, self.reads.clone()),
        )))
    }
}
struct SlowFile(std::fs::File, Arc<AtomicUsize>);
impl Read for SlowFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.1.fetch_add(1, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(((read * 19 + 7) % 51) as u64));
        self.0.read(buf)
    }
}
impl Seek for SlowFile {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.0.seek(from)
    }
}
#[test]
#[cfg_attr(debug_assertions, ignore = "60 second wall-clock release gate")]
fn n10_2_and_4_realtime() {
    let (mut c, mut r) = setup(16);
    let a = Fixture::new(Format::Vorbis, 126 * RATE, "stream");
    let b = Fixture::new(Format::Opus, 126 * RATE, "stream");
    let reads = Arc::new(AtomicUsize::default());
    let mut ids = [0; 16];
    for (i, id) in ids.iter_mut().enumerate() {
        let file = if i % 2 == 0 { &a } else { &b };
        let p: Arc<dyn Provider> = Arc::new(Delayed {
            path: file.path.clone(),
            reads: reads.clone(),
        });
        let d = desc(2 + (i % 2) as u32, file.frames, i as u64);
        *id = c
            .feature(|f, desk| f.media.create(&d, Bytes::Provider(&p), desk))
            .unwrap();
    }
    wait(&mut c, KLANG_EVENT_CLIP_READY, 16);
    let mut events = [KlangEvent::default(); 128];
    let mut underruns = 0;
    let start = Instant::now();
    let mut cpu = 0;
    let mut recording = vec![0.; RATE * 2];
    let mut times = Vec::new();
    let warm = 320;
    for block in 0..warm + 60 * RATE / 256 {
        if block < warm && block % 20 == 0 {
            let i = block / 20;
            c.play(
                &KlangVoiceCommand {
                    source: ids[i],
                    pitch: 0.5 + 0.1 * i as f32,
                    gain: 0.1,
                    ..defaults::voice_command()
                },
                None,
            )
            .unwrap();
        }
        if block == warm {
            cpu = c.feature(|f, _| f.media.worker_cpu_ns());
        }
        let mut out = [0.; 512];
        let t = Instant::now();
        let before = heap_operations();
        r.render_interleaved(&mut out, 2);
        assert_eq!(heap_operations(), before);
        times.push(t.elapsed().as_secs_f64() * 1e6);
        c.update();
        if let Some(dst) = recording
            .get_mut(block * 512..)
            .and_then(|x| x.get_mut(..512))
        {
            dst.copy_from_slice(&out);
        }
        assert!(out.iter().all(|x| x.is_finite()));
        let n = c.poll_events(&mut events);
        for e in &events[..n] {
            if e.kind == KLANG_EVENT_STREAM_UNDERRUN {
                underruns += 1;
            }
            assert_ne!(e.kind, KLANG_EVENT_CLIP_READY, "decode failure {e:?}");
            assert_ne!(e.kind, KLANG_EVENT_VOICE_ENDED, "premature stop {e:?}");
        }
        let due = Duration::from_secs_f64((block + 1) as f64 * 256. / RATE as f64);
        thread::sleep(due.saturating_sub(start.elapsed()));
    }
    let elapsed = c
        .feature(|f, _| f.media.worker_cpu_ns())
        .saturating_sub(cpu);
    let percent = elapsed as f64 / 6e8;
    let report = AudioReport::measure(&recording, 48000);
    println!(
        "N10.2/4 8+8 streams for 60s reads={} underruns={underruns} worker CPU {percent:.3}% heap operations 0 render us {:?} {report:?}",
        reads.load(Ordering::Relaxed),
        klang_bench::BlockTimes::of(times)
    );
    assert!(report.rms_db > -65. && report.non_finite == 0 && report.true_peak_db <= -0.3);
    assert_eq!(underruns, 0);
    #[cfg(target_os = "macos")]
    assert!(percent > 0. && percent <= 10.);
}

/// The Unity gate uses 8 short and 6 long copies of the two independently
/// encoded lengths: exactly 115,200,000 stereo frames (40 minutes).
#[test]
#[ignore = "set KLANG_U9_FIXTURES to prepare the development player inputs"]
fn prepare_u9() {
    let dir = std::path::PathBuf::from(std::env::var_os("KLANG_U9_FIXTURES").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    for frames in [8_228_571, 8_228_572] {
        let data = audio(frames)
            .encode(Format::Opus, 128, frames as u32)
            .unwrap();
        std::fs::write(dir.join(format!("{frames}.ogg")), data).unwrap();
    }
}

/// On a G3-only branch klang_engine_get_stats is still gated on G6.
/// Read the same MediaStats field directly on the Unity test assets.
#[test]
#[ignore = "run after prepare_u9 with KLANG_U9_FIXTURES set"]
fn u9_media() {
    let dir = std::path::PathBuf::from(std::env::var_os("KLANG_U9_FIXTURES").unwrap());
    let (mut c, mut renderer) = setup(16);
    let mut ids = Vec::new();
    for i in 0..14 {
        let frames = 8_228_571 + usize::from(i >= 8);
        let path = dir.join(format!("{frames}.ogg"));
        let d = desc(3, frames, i);
        ids.push(
            c.feature(|f, desk| {
                f.media.create(
                    &d,
                    Bytes::File {
                        path: path.to_str().unwrap(),
                        offset: 0,
                        length: 0,
                    },
                    desk,
                )
            })
            .unwrap(),
        );
    }
    wait(&mut c, KLANG_EVENT_CLIP_READY, 14);
    let media = c.feature(|_, d| d.stats.media);
    println!("U9.1 {media:?} for 40 min plus short clips accounted separately");
    assert!(media.media_bytes <= 8_000_000);
    for id in ids {
        c.destroy_clip(id).unwrap();
    }
    for _ in 0..8 {
        render(&mut c, &mut renderer, &mut [0.; 512]);
    }
    wait(&mut c, KLANG_EVENT_CLIP_RELEASED, 14);
    assert_eq!(c.feature(|_, d| d.stats.media.media_bytes), 16 * 131072);
}

/// Debugger boundary for the syscall trace, outside the render interval.
#[inline(never)]
#[unsafe(no_mangle)]
pub extern "C" fn klang_n10_marker(index: u32) {
    std::hint::black_box(index);
}

/// Dedicated thread for Instruments or perf. After the barrier this thread
/// does nothing except render and wait on a shared counter. The controller
/// supplies wall-clock pacing on the test thread.
#[test]
#[ignore = "N10.4 run alone under the platform syscall tracer"]
fn n10_trace() {
    let (mut c, mut r) = setup(16);
    let x = audio(RATE * 5);
    let v = x.encode(Format::Vorbis, 128, 99).unwrap();
    let o = x.encode(Format::Opus, 128, 100).unwrap();
    let mut ids = Vec::new();
    for i in 0..16 {
        let bytes = if i % 2 == 0 { &v } else { &o };
        let d = desc(2 + (i % 2) as u32, 5 * RATE, i);
        ids.push(
            c.feature(|f, desk| f.media.create(&d, Bytes::Memory(bytes), desk))
                .unwrap(),
        );
    }
    wait(&mut c, KLANG_EVENT_CLIP_READY, 16);
    for id in ids {
        c.play(
            &KlangVoiceCommand {
                source: id,
                gain: 0.02,
                ..defaults::voice_command()
            },
            None,
        )
        .unwrap();
    }
    let step = Arc::new(AtomicUsize::new(0));
    let timer = step.clone();
    let render = thread::Builder::new()
        .name("KlangN10Render".into())
        .spawn(move || {
            let mut block = [0.; 512];
            klang_n10_marker(0);
            let before = heap_operations();
            for i in 0..750 {
                while timer.load(Ordering::Acquire) <= i {
                    std::hint::spin_loop();
                }
                r.render_interleaved(&mut block, 2);
            }
            klang_n10_marker(1);
            (heap_operations() - before, r)
        })
        .unwrap();
    for i in 1..=750 {
        step.store(i, Ordering::Release);
        thread::sleep(Duration::from_millis(5));
        c.update();
    }
    let (ops, _r) = render.join().unwrap();
    println!("KlangN10Render heap operations {ops}");
    assert_eq!(ops, 0);
}

/// On Darwin count *all* system calls made by the process across each render.
/// The worker is parked, control does not call update during this interval,
/// and the render reads the 16 heads. The observer itself costs one Mach call.
/// Run under --test-threads=1, since these counters are process-wide.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(debug_assertions, ignore = "requires serialized release execution")]
fn n10_4_darwin_syscalls() {
    fn counters() -> [i32; 2] {
        unsafe extern "C" {
            static mach_task_self_: u32;
            fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
        }
        let mut words = [0; 8];
        let mut count = 8;
        // SAFETY: TASK_EVENTS_INFO = 2, eight integer_t fields on macOS,
        // including syscalls_mach and syscalls_unix at indices 5 and 6.
        let status = unsafe { task_info(mach_task_self_, 2, words.as_mut_ptr(), &mut count) };
        assert_eq!((status, count), (0, 8));
        [words[5], words[6]]
    }
    let (mut c, mut r) = setup(16);
    let x = audio(RATE);
    let v = x.encode(Format::Vorbis, 128, 99).unwrap();
    let o = x.encode(Format::Opus, 128, 100).unwrap();
    for i in 0..16 {
        let bytes = if i % 2 == 0 { &v } else { &o };
        let d = desc(2 + (i % 2) as u32, RATE, i);
        let id = c
            .feature(|f, desk| f.media.create(&d, Bytes::Memory(bytes), desk))
            .unwrap();
        c.play(
            &KlangVoiceCommand {
                source: id,
                gain: 0.02,
                ..defaults::voice_command()
            },
            None,
        )
        .unwrap();
    }
    wait(&mut c, KLANG_EVENT_CLIP_READY, 16);
    thread::sleep(Duration::from_millis(10));
    let mut block = [0.; 512];
    let mut trace = [[0i32; 2]; 33];
    let operations = heap_operations();
    let baseline = counters();
    trace[0] = counters();
    for point in trace.iter_mut().skip(1) {
        r.render_interleaved(&mut block, 2);
        *point = counters();
    }
    assert_eq!(heap_operations(), operations);
    assert!(block.iter().any(|x| x.abs() > 0.001));
    println!("N10.4 Darwin 16 streams, 32 renders, process-wide Mach/Unix counters {trace:?}");
    assert_eq!(
        [trace[0][0] - baseline[0], trace[0][1] - baseline[1]],
        [1, 0]
    );
    for pair in trace.windows(2) {
        assert_eq!(
            [pair[1][0] - pair[0][0] - 1, pair[1][1] - pair[0][1]],
            [0, 0]
        );
    }
}
