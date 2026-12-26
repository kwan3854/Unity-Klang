mod common;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::common::*;
    use klang_spatial::*;
    use klang_synth::*;
    use std::{hint::black_box, time::Instant};

    #[test]
    fn active_32_voices() {
        let mut voices: Vec<_> = (0..32)
            .map(|i| {
                let mut m = ModalVoice::new(48000).unwrap();
                m.trigger(hit(), i).unwrap();
                let mut e = EarlyReflectionEngine::new(48000).unwrap();
                e.set_probe(
                    room(i as f32 / 20.).unwrap(),
                    Some(RoomPreset::TimberLivingRoom.settings()),
                )
                .unwrap();
                (
                    m,
                    propagation().unwrap(),
                    BinauralPanner::new(48000).unwrap(),
                    e,
                )
            })
            .collect();
        let mut late = LateReverb::new(48000).unwrap();
        late.set_room(RoomPreset::TimberLivingRoom.settings())
            .unwrap();
        let mut mono = [0.; 256];
        let mut stereo = [[0.; 2]; 256];
        let mut mix = [[0.; 2]; 256];
        let mut send = [0.; 256];
        let mut times = Vec::new();
        let count = if cfg!(debug_assertions) { 32 } else { 2000 };
        for n in 0..count + 20 {
            let start = Instant::now();
            mix.fill([0.; 2]);
            send.fill(0.);
            for (i, (m, path, pan, e)) in voices.iter_mut().enumerate() {
                if (n + i) % 100 == 0 {
                    m.trigger(hit(), n as u32).unwrap();
                }
                assert!(m.is_active());
                let angle = (i * 11) as f32 + n as f32 * 0.18;
                pan.set_params(pose(angle.rem_euclid(360.) - 180.), OutputMode::Headphones)
                    .unwrap();
                m.render(&mut mono);
                path.process(&mut mono);
                pan.process(&mono, &mut stereo).unwrap();
                e.process(&mono, &mut stereo, Some(&mut send)).unwrap();
                for (a, b) in mix.iter_mut().zip(&stereo) {
                    a[0] += b[0];
                    a[1] += b[1];
                }
            }
            late.process(&send, &mut mix).unwrap();
            black_box(&mix);
            let duration = start.elapsed().as_secs_f64() * 1000.;
            if n >= 20 {
                times.push(duration);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "32 active modal + propagation + moving HRTF + six taps + shared FDN-8, 256 @ 48 kHz, {count} blocks: mean {:.4} ms, p50 {:.4}, p95 {:.4}, p99 {:.4}, max {:.4} ms",
            times.iter().sum::<f64>() / count as f64,
            times[count / 2],
            times[count * 95 / 100],
            times[count * 99 / 100],
            times[count - 1]
        );
    }
}
