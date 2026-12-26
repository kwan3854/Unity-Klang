//! Reproducible mutation fuzz targets. Run with --ignored --test-threads=3.
//! Keep valid Ogg CRCs on audio mutations so they reach the packet decoders.
#![allow(clippy::unwrap_used)]
use klang_bake::encode::Audio;
use klang_codec::{Decoder, Format, adpcm};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
fn cpu_time() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    // SAFETY: Darwin CLOCK_THREAD_CPUTIME_ID takes no pointers.
    unsafe { clock_gettime_nsec_np(16) }
}
#[cfg(not(target_os = "macos"))]
fn cpu_time() -> u64 {
    0
}

fn exercise(name: &str, mut action: impl FnMut(&mut dyn FnMut() -> usize)) {
    let mut state = 0x843219a7u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    let start = Instant::now();
    let mut runs = 0u64;
    let mut worst = Duration::ZERO;
    let mut worst_cpu = 0;
    while start.elapsed().as_secs() < 600 {
        let t = Instant::now();
        let cpu = cpu_time();
        action(&mut random);
        worst_cpu = worst_cpu.max(cpu_time().saturating_sub(cpu));
        worst = worst.max(t.elapsed());
        runs += 1;
    }
    println!(
        "{name} duration={:?} cases={runs} worst={worst:?} max_cpu_ns={worst_cpu}",
        start.elapsed()
    );
    assert!(worst < Duration::from_millis(100));
}
#[test]
#[ignore = "N10.6 ten-minute mutation campaign"]
fn fuzz_adpcm() {
    exercise("ADPCM", |rand| {
        let mut x = [0u8; 256];
        for b in &mut x {
            *b = rand() as u8;
        }
        let mut n = rand() % 257;
        if rand() % 2 == 0 {
            n = 256;
            x[2] %= 89;
            x[3] = 0;
        }
        let mut out = [0; adpcm::FRAMES];
        std::hint::black_box(adpcm::decode(&x[..n], &mut out));
        std::hint::black_box(out);
    });
}
fn ogg(format: Format) {
    let audio = Audio {
        channels: 2,
        rate: 48000,
        pcm: (0..18000).map(|i| 0.3 * (i as f32 * 0.134).sin()).collect(),
    };
    let bytes = audio.encode(format, 128, 17).unwrap();
    let mut pages = Vec::new();
    let mut p = 0;
    while p < bytes.len() {
        let header = p + 27 + usize::from(bytes[p + 26]);
        let body = bytes[p + 27..header]
            .iter()
            .map(|&n| usize::from(n))
            .sum::<usize>();
        pages.push((p, header, header + body));
        p = header + body;
    }
    exercise(&format!("{format:?}"), |rand| {
        let mut data = bytes.clone();
        let (start, body, end) = pages[rand() % pages.len()];
        let mode = rand() % 8;
        if mode == 0 {
            data.truncate(rand() % bytes.len());
        } else {
            for _ in 0..=rand() % 6 {
                let min = if mode == 1 { start } else { body };
                data[min + rand() % (end - min)] ^= 1 << (rand() % 8);
            }
            if mode >= 2 && (start == 0 || start >= pages[2].0) {
                data[start + 22..start + 26].fill(0);
                let mut crc = 0u32;
                for byte in &data[start..end] {
                    crc ^= u32::from(*byte) << 24;
                    for _ in 0..8 {
                        crc = if crc >> 31 == 0 {
                            crc << 1
                        } else {
                            (crc << 1) ^ 0x04c11db7
                        };
                    }
                }
                data[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
            }
        }
        if let Ok(mut d) = Decoder::open(Cursor::new(data)) {
            let _ = d.seek((rand() % 9200) as u64);
            let _ = d.read(&mut [0.; 18000]);
        }
    });
}
#[test]
#[ignore = "N10.6 ten-minute mutation campaign"]
fn fuzz_opus() {
    ogg(Format::Opus)
}
#[test]
#[ignore = "N10.6 ten-minute mutation campaign"]
fn fuzz_vorbis() {
    ogg(Format::Vorbis)
}
