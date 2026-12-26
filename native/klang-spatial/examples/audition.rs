//! cargo run --release --example audition -- <output-directory>
//! Offline demo assembly and WAV export. No assets or plug-ins required.
use klang_spatial::*;
use klang_synth::*;
use std::{
    f32::consts::TAU,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

trait Valid<T> {
    fn valid(self) -> io::Result<T>;
}
impl<T> Valid<T> for Option<T> {
    fn valid(self) -> io::Result<T> {
        self.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid audition settings"))
    }
}

const FS: u32 = 48000;
const HZ: f32 = FS as f32;
const BLOCK: usize = 120;

fn frames(s: f32) -> usize {
    (s * HZ).round() as usize
}

fn wav(path: &Path, pcm: &[[f32; 2]]) -> io::Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    let bytes = pcm.len() as u32 * 4;
    let peak = pcm.iter().flatten().map(|v| v.abs()).fold(0.0, f32::max);
    let rms = (pcm
        .iter()
        .flatten()
        .map(|v| f64::from(*v).powi(2))
        .sum::<f64>()
        / (pcm.len() * 2) as f64)
        .sqrt();
    println!(
        "{}: {:.2} s, peak {:.2} dBFS, RMS {:.2} dBFS",
        path.display(),
        pcm.len() as f32 / HZ,
        20. * peak.log10(),
        20. * rms.log10()
    );
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + bytes).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16_u32.to_le_bytes())?;
    f.write_all(&1_u16.to_le_bytes())?;
    f.write_all(&2_u16.to_le_bytes())?;
    f.write_all(&FS.to_le_bytes())?;
    f.write_all(&(4 * FS).to_le_bytes())?;
    f.write_all(&4_u16.to_le_bytes())?;
    f.write_all(&16_u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&bytes.to_le_bytes())?;
    for &x in pcm.iter().flatten() {
        assert!(x.is_finite() && x.abs() < 0.90);
        f.write_all(&((x * 32767.).round() as i16).to_le_bytes())?;
    }
    f.flush()
}

fn hit(striker: Material, target: Material, speed: f32, position: f32) -> ModalTrigger {
    ModalTrigger {
        pair: MaterialPair {
            striker,
            target,
            modifier: SurfaceModifier::Dry,
        },
        mass_kg: target.preset().reference_mass_kg,
        velocity_mps: speed,
        position,
        wetness: 0.,
        striker_hardness: striker.preset().hardness,
    }
}

fn impact(striker: Material, target: Material, speed: f32, position: f32) -> io::Result<Vec<f32>> {
    let mut voice = ModalVoice::new(FS).valid()?;
    let event = hit(striker, target, speed, position);
    if matches!(target, Material::EnamelPot | Material::ThinTin) {
        // Slightly oval rims split nearly degenerate pairs of bending modes.
        // Preserve the eight canonical poles and author the other eight.
        let tin = target == Material::ThinTin;
        let modes: [Mode; 16] = std::array::from_fn(|i| {
            let mut m = target.preset().modes[i % 8];
            if i >= 8 {
                let spread = [0.994, 1.004, 0.988, 1.017, 0.981, 1.012, 0.974, 1.027][i % 8];
                m.hz *= 1. + (spread - 1.) * if tin { 2.15 } else { 1. };
                m.t60_s *= 0.69;
                m.gain *= 0.64;
            }
            m
        });
        voice
            .trigger_patch(
                event,
                ModalPatch {
                    modes: &modes,
                    brightness: 1.18,
                    ..ModalPatch::preset(target)
                },
                0xbead_1234,
            )
            .valid()?;
    } else {
        voice.trigger(event, 0xbead_1234).valid()?;
    }
    let mut out = vec![0.; frames(2.5)];
    voice.render(&mut out);
    Ok(out)
}

fn drag(rope: bool) -> io::Result<Vec<f32>> {
    let mut s = ContinuousFrictionSynth::new(
        FS,
        Material::WoodHard,
        if rope {
            Material::WoodHard
        } else {
            Material::HollowPlank
        },
        1288,
    )
    .valid()?;
    let mut out = vec![0.; frames(2.7)];
    for (i, block) in out.chunks_mut(BLOCK).enumerate() {
        let t = (i * BLOCK) as f32 / HZ;
        let phase = (t * if rope { 1.53 } else { 0.91 }).fract();
        let pull = (phase * 3.8).min((0.84 - phase) * 3.2).clamp(0., 1.);
        let w = if t < 1.94 { pull } else { 0. };
        let strain = 0.80 + 0.09 * phase + 0.04 * (77. * t).sin();
        let (speed, roughness, tension) = if rope {
            (
                0.15 + 0.081 * (13. * t).sin() + 0.054 * (37. * t).sin(),
                0.43,
                strain,
            )
        } else {
            (1.15 + 0.4 * (21. * t).sin(), 0.7, 0.13)
        };
        s.set_params(FrictionParams {
            slide_speed_mps: speed * w,
            normal_force_n: 210. * w,
            roughness,
            tension,
        })
        .valid()?;
        s.render(block);
    }
    Ok(out)
}

fn water() -> io::Result<Vec<f32>> {
    let mut s = FluidWindSynth::new(FS, 19281).valid()?;
    let mut out = vec![0.; frames(1.5)];
    for (i, block) in out.chunks_mut(BLOCK).enumerate() {
        let t = (i * BLOCK) as f32 / HZ;
        let strength = (1. - t / 1.12).max(0.).powi(4);
        s.set_params(FlowParams {
            kind: FlowKind::Water,
            flow_lps: 18. * strength,
            splash_litres: match i {
                0 => 6.,
                64 => 1.1,
                170 => 0.25,
                _ => 0.,
            },
            nozzle_pressure_kpa: 230. * strength,
        })
        .valid()?;
        s.render(block);
    }
    Ok(out)
}

fn character(reaction: Reaction) -> io::Result<Vec<f32>> {
    let mut s = FormantGibberishSynth::new(FS).valid()?;
    let mut out = vec![0.; frames(0.9)];
    s.trigger(
        GibberishParams {
            reaction,
            base_pitch_hz: 160.,
            syllables_per_s: 3.6,
            contour_st: reaction.contour(Emotion::Excited),
        },
        0.92,
        0.105,
        918,
    )
    .valid()?;
    s.render(&mut out);
    Ok(out)
}

// Offline level matching by event. No gain riding within a decay.
fn mix(dst: &mut [f32], at: f32, src: &[f32], peak: f32) {
    let top = src.iter().map(|s| s.abs()).fold(0., f32::max);
    let gain = peak / top.max(1e-6);
    for (x, y) in dst[frames(at)..].iter_mut().zip(src) {
        *x += gain * y;
    }
}

fn showcase() -> io::Result<Vec<[f32; 2]>> {
    use Material::*;
    let mut mono = vec![0.; frames(13.5)];
    for (at, striker, target, speed, pos, peak) in [
        (0.20, WoodHard, ClaySkinSlap, 5.7, 0.36, 0.80),
        (1.04, WoodHard, EnamelPot, 5.75, 0.29, 0.58),
        (2.82, WoodHard, PlasticHard, 5.6, 0.38, 0.72),
        (3.68, WoodHard, ThinTin, 5.85, 0.21, 0.64),
        (4.98, Rubber, ClaySkinSlap, 5.5, 0.27, 0.72),
    ] {
        mix(&mut mono, at, &impact(striker, target, speed, pos)?, peak);
    }
    mix(&mut mono, 5.70, &drag(false)?, 0.55);
    mix(&mut mono, 8.05, &drag(true)?, 0.52);
    mix(&mut mono, 10.45, &water()?, 0.62);
    mix(&mut mono, 12.23, &character(Reaction::Aha)?, 0.50);
    Ok(mono.into_iter().map(|x| [x, x]).collect())
}

fn probe(zone: RoomPreset) -> io::Result<KlangAcousticProbeData> {
    use RoomPreset::*;
    let (d, m) = match zone {
        OutdoorYard => ([0., 0., 0., 1.5, 0., 0.], Material::GrassFoliage),
        ConcreteGarage => ([5.4, 4.1, 2.8, 1.5, 8.4, 5.3], Material::StoneConcrete),
        TiledBathroom => ([1.45, 1.2, 1.05, 1.5, 2.1, 1.4], Material::CeramicGlass),
        _ => ([3.1, 2.7, 1.8, 1.5, 4.1, 2.3], Material::WoodHard),
    };
    let p = m.preset();
    ProbeInput {
        walls: d.map(|distance_m| {
            (distance_m > 0.).then_some(WallHit {
                distance_m,
                absorption_1k: p.absorption[0],
                scattering: p.scattering,
            })
        }),
        source_m: [0.45, 0., 1.25],
        listener_right: AXES[0],
        rays: [RayLoss::default(); 5],
    }
    .estimate()
    .valid()
}

fn walkthrough() -> io::Result<Vec<[f32; 2]>> {
    use Material::*;
    use RoomPreset::*;
    let mut src = vec![0.; frames(23.)];
    let mut air = FluidWindSynth::new(FS, 4528).valid()?;
    air.set_params(FlowParams {
        kind: FlowKind::AirJet,
        flow_lps: 6.,
        splash_litres: 0.,
        nozzle_pressure_kpa: 415.,
    })
    .valid()?;
    air.render(&mut src[..frames(12.)]);
    for (i, x) in src.iter_mut().enumerate() {
        let t = i as f32 / HZ;
        *x *= (t * 6.).min((12. - t) * 4.).clamp(0., 1.) * (0.43 + 0.09 * (5. * t).sin());
    }
    let knock = impact(WoodHard, PlasticHard, 5., 0.39)?;
    let clink = impact(WoodHard, ThinTin, 4.8, 0.26)?;
    let pop = impact(WoodHard, ClaySkinSlap, 5.2, 0.35)?;
    for i in 0..24 {
        mix(
            &mut src,
            0.18 + i as f32 * 0.49,
            if i % 2 == 0 { &knock } else { &clink },
            0.33,
        );
    }
    let voice = character(Reaction::Hey)?;
    for i in 0..4 {
        let at = 12.18 + 2.4 * i as f32;
        mix(&mut src, at, &pop, 0.61);
        mix(&mut src, at + 0.39, &knock, 0.59);
        mix(&mut src, at + 0.92, &voice, 0.41);
    }
    let mut stereo = vec![[0.; 2]; src.len()];
    let mut path = PropagationProcessor::new(FS).valid()?;
    let mut pan = BinauralPanner::new(FS).valid()?;
    let mut early = EarlyReflectionEngine::new(FS).valid()?;
    let mut late = LateReverb::new(FS).valid()?;
    let distance = DistanceParams {
        near_m: 1.,
        far_m: 60.,
        curve: Rolloff::InverseSquare,
        air_loss_db_per_m_at_8k: 0.04,
    };
    let zones = [OutdoorYard, TimberLivingRoom, ConcreteGarage, TiledBathroom];
    for (i, (mono, out)) in src
        .chunks_mut(BLOCK)
        .zip(stereo.chunks_mut(BLOCK))
        .enumerate()
    {
        let t = (i * BLOCK) as f32 / HZ;
        let azimuth_deg = if t < 5. {
            (180. + t * 72.).rem_euclid(360.) - 180.
        } else {
            27. * ((t - 8.6) * 4.).clamp(0., 1.)
        };
        let elevation_deg = if (5.0..8.6).contains(&t) {
            -85. * ((t - 5.) * 4.).min(1.) * ((8.6 - t) * 4.).min(1.) * ((t - 5.) * TAU / 7.2).cos()
        } else {
            0.
        };
        let w = ((t - 9.) * 3.5).min((11.6 - t) * 2.5).clamp(0., 1.);
        let wall = Occlusion::from_rays(
            [RayLoss {
                db_1k: 13. * w,
                db_4k: 27. * w,
            }; 5],
        )
        .valid()?;
        path.set_params(distance, 1.15, wall).valid()?;
        path.process(mono);
        pan.set_params(
            HrtfParams {
                azimuth_deg,
                elevation_deg,
                distance_m: 1.15,
                head_radius_m: 0.0875,
            },
            OutputMode::Headphones,
        )
        .valid()?;
        pan.process(mono, out).valid()?;
        let mut room = zones[0].settings();
        let mut zone = zones[0];
        for (j, next) in zones.iter().enumerate().skip(1) {
            let d = (t - 12. - 2.4 * j as f32) / 0.28;
            room = room.doorway(next.settings(), d).valid()?;
            if d >= 0. {
                zone = *next;
            }
        }
        early.set_probe(probe(zone)?, Some(room)).valid()?;
        late.set_room(room).valid()?;
        let mut send = [0.; BLOCK];
        early
            .process(mono, out, Some(&mut send[..mono.len()]))
            .valid()?;
        late.process(&send[..mono.len()], out).valid()?;
    }
    let peak = stereo.iter().flatten().map(|v| v.abs()).fold(0.0, f32::max);
    for x in stereo.iter_mut().flatten() {
        *x *= 0.75 / peak;
    }
    Ok(stereo)
}

fn main() -> io::Result<()> {
    let path = std::env::args_os().nth(1).unwrap_or_else(|| ".".into());
    let dir = Path::new(&path);
    wav(&dir.join("klang_p2_synth_demo.wav"), &showcase()?)?;
    wav(&dir.join("klang_p2_spatial_demo.wav"), &walkthrough()?)
}
