//! SPEC_02 spatial controls, direct path, room sends and proximity voice.
//! Coordinates are metres in Unity's +X right, +Y up, +Z forward frame.
//! Constructors reserve delay storage. Run them and drop the processors off
//! the audio thread. Process into caller-owned mono or [left, right] slices.
#![forbid(unsafe_code)]
#![no_std]

#[cfg_attr(not(test), macro_use)]
extern crate alloc;
#[cfg(test)]
#[macro_use]
extern crate std;

// Cargo may unify num-traits with a std-enabled host tool. In that case the
// inherent float methods take precedence over the no_std libm extension.
macro_rules! float_math {
    () => {
        #[allow(unused_imports)]
        use num_traits::Float as _;
    };
}

float_math!();
pub mod binaural;
mod convolver;
mod dsp;
pub mod hrtf;
pub mod propagation;
pub mod reflections;
pub mod soundfield;
pub mod voice_pipe;

pub use binaural::{Align, BinauralPanner, OutputMode, common_delay};
pub use dsp::{BLOCK, Planar};
pub use propagation::PropagationProcessor;
pub use reflections::{EarlyReflectionEngine, LateReverb};
pub use voice_pipe::{ProximityVoicePipe, VoiceLevels, VoiceProducer};

use core::f32::consts::FRAC_PI_4;

pub const SOUND_SPEED_MPS: f32 = 343.0;
pub const MAX_ITD_S: f32 = 0.00072;
pub const OPEN_LPF_HZ: f32 = 20_000.0;
pub const AXES: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn unit(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy)]
pub struct HrtfParams {
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    pub distance_m: f32,
    pub head_radius_m: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct BinauralCues {
    /// Left minus right arrival time. A positive value delays the left ear.
    pub itd_s: f32,
    /// High-frequency asymptotes in dB, [left, right].
    pub shadow_db: [f32; 2],
    pub shadow_corner_hz: f32,
    pub pinna_notch_hz: f32,
    pub pinna_peak_hz: f32,
    pub near_bass_db: f32,
    pub lateral: f32,
}

impl HrtfParams {
    pub fn cues(self) -> Option<BinauralCues> {
        if !finite(&[
            self.azimuth_deg,
            self.elevation_deg,
            self.distance_m,
            self.head_radius_m,
        ]) || self.distance_m < 0.0
            || self.head_radius_m <= 0.0
        {
            return None;
        }
        let (sin, cos) = self.azimuth_deg.clamp(-180.0, 180.0).to_radians().sin_cos();
        let elevation = self.elevation_deg.clamp(-90.0, 90.0).to_radians();
        let level = elevation.cos().max(0.0);
        Some(BinauralCues::toward(
            [sin * level, elevation.sin(), cos * level],
            self.distance_m,
            self.head_radius_m,
        ))
    }
}

impl BinauralCues {
    /// Cues of a source in the direction `right, up, forward`, a unit vector in the frame of the
    /// listener. A source that is wide or all around has less of `right`.
    pub fn toward([right, up, forward]: [f32; 3], distance_m: f32, head_radius_m: f32) -> Self {
        let lateral = right.clamp(-1.0, 1.0);
        let up = up.clamp(-1.0, 1.0);
        let rear = (-forward).clamp(0.0, 1.0);
        let radius = head_radius_m.clamp(0.06, 0.11);
        let itd_s =
            (radius / SOUND_SPEED_MPS * (lateral.asin() + lateral)).clamp(-MAX_ITD_S, MAX_ITD_S);
        Self {
            itd_s,
            lateral,
            shadow_db: [-16.0 * lateral.max(0.0), -16.0 * (-lateral).max(0.0)],
            shadow_corner_hz: 4800.0 - 3300.0 * lateral.abs(),
            pinna_notch_hz: 7900.0 + 2200.0 * up - 850.0 * rear,
            pinna_peak_hz: 3450.0 + 650.0 * up - 350.0 * rear,
            near_bass_db: 4.0 * (1.0 - unit(distance_m / 0.75)).powi(2),
        }
    }
}

/// Speaker output has no head delay or spectral pinna cues.
pub fn speaker_gains(lateral: f32, width: f32) -> Option<[f32; 2]> {
    if !finite(&[lateral, width]) {
        return None;
    }
    let (r, l) = ((1.0 + lateral.clamp(-1.0, 1.0) * unit(width)) * FRAC_PI_4).sin_cos();
    Some([l.max(0.0), r])
}

/// Four consecutive samples. Interpolate from x[1] to x[2] for t in [0,1].
pub fn hermite([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let t = unit(t);
    let m = 0.5 * (c - a);
    let n = 0.5 * (d - b);
    let y = b + t * (m + t * (3.0 * (c - b) - 2.0 * m - n + t * (2.0 * (b - c) + m + n)));
    if y.is_normal() { y } else { 0.0 }
}

#[derive(Debug, Clone, Copy)]
pub enum Rolloff {
    InverseSquare,
    Log,
    /// Non-increasing gains at normalized distances i/31 (SPEC_01).
    Custom([f32; 32]),
}

#[derive(Debug, Clone, Copy)]
pub struct DistanceParams {
    pub near_m: f32,
    pub far_m: f32,
    pub curve: Rolloff,
    pub air_loss_db_per_m_at_8k: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct DirectPath {
    pub gain: f32,
    pub air_lpf_hz: f32,
}

impl DistanceParams {
    pub fn evaluate(self, distance_m: f32) -> Option<DirectPath> {
        if !finite(&[
            self.near_m,
            self.far_m,
            distance_m,
            self.air_loss_db_per_m_at_8k,
        ]) || self.near_m < 0.01
            || self.far_m <= self.near_m
            || self.far_m > 10_000.0
            || distance_m < 0.0
            || self.air_loss_db_per_m_at_8k < 0.0
        {
            return None;
        }
        let distance = distance_m.clamp(self.near_m, self.far_m);
        let delta = distance - self.near_m;
        let range = self.far_m - self.near_m;
        let u = unit(delta / range);
        let gain = match self.curve {
            // Convert the inverse-square intensity to amplitude. Fade out in the last 5%.
            Rolloff::InverseSquare => self.near_m / distance * unit((1.0 - u) * 20.0),
            Rolloff::Log => {
                unit(1.0 - (delta / self.near_m).ln_1p() / (range / self.near_m).ln_1p())
            }
            Rolloff::Custom(g) => {
                if !finite(&g) || g[0] != 1.0 || g[31] != 0.0 || g.windows(2).any(|p| p[0] < p[1]) {
                    return None;
                }
                let idx = ((u * 31.0) as usize).min(30);
                g[idx] + (g[idx + 1] - g[idx]) * (31.0 * u - idx as f32)
            }
        };
        let loss = (delta * self.air_loss_db_per_m_at_8k).min(80.0);
        Some(DirectPath {
            gain,
            air_lpf_hz: lpf_for_ratio(8000.0, 10.0_f32.powf(-loss / 20.0)),
        })
    }
}

fn lpf_for_ratio(hz: f32, ratio: f32) -> f32 {
    let r = unit(ratio);
    (hz * r / (1.0 - r * r).max(1e-8).sqrt()).clamp(180.0, OPEN_LPF_HZ)
}

/// Both velocities are projections onto the listener-to-source unit vector.
pub fn doppler(listener_mps: f32, source_mps: f32, previous: f32, dt_s: f32) -> Option<f32> {
    if !finite(&[listener_mps, source_mps, previous, dt_s]) || dt_s < 0.0 {
        return None;
    }
    let target = doppler_target(listener_mps, source_mps)?;
    Some(smooth(previous.clamp(0.5, 2.0), target, dt_s, 0.03))
}

fn doppler_target(listener_mps: f32, source_mps: f32) -> Option<f32> {
    if !finite(&[listener_mps, source_mps]) {
        return None;
    }
    let c = SOUND_SPEED_MPS;
    Some(
        ((c + listener_mps.clamp(-250.0, 250.0)) / (c + source_mps.clamp(-250.0, 250.0)))
            .clamp(0.5, 2.0),
    )
}

fn smooth(old: f32, new: f32, dt: f32, tau: f32) -> f32 {
    old + (new - old) * (1.0 - (-dt / tau).exp())
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RayLoss {
    /// Accumulated transmission loss along one path. Zero in both bands means clear.
    pub db_1k: f32,
    pub db_4k: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Occlusion {
    /// 1 - effective low-band pressure gain.
    pub factor: f32,
    pub lpf_hz: f32,
}

impl Occlusion {
    /// Centre ray has weight 1/2. The four shoulder rays get 1/8 each.
    pub fn from_rays(rays: [RayLoss; 5]) -> Option<Self> {
        let (mut lo, mut hi) = (0.0, 0.0);
        for (i, ray) in rays.into_iter().enumerate() {
            if !finite(&[ray.db_1k, ray.db_4k]) || ray.db_1k < 0.0 || ray.db_4k < 0.0 {
                return None;
            }
            let w = if i == 0 { 0.5 } else { 0.125 };
            lo += w * 10.0_f32.powf(-ray.db_1k.min(80.0) / 10.0);
            hi += w * 10.0_f32.powf(-ray.db_4k.min(80.0) / 10.0);
        }
        Some(Self {
            factor: unit(1.0 - lo.sqrt()),
            lpf_hz: lpf_for_ratio(4000.0, (hi / lo).sqrt()),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WallHit {
    pub distance_m: f32,
    pub absorption_1k: f32,
    pub scattering: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EarlyReflection {
    pub delay_s: f32,
    pub gain: f32,
    pub pan: f32,
}

/// Native value snapshot. Copy fields explicitly at ABI boundaries (SPEC_01).
/// All six-element arrays are in AXES order. A miss has distance zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KlangAcousticProbeData {
    pub distance_m: [f32; 6],
    pub absorption_1k: [f32; 6],
    pub volume_m3: f32,
    pub rt60_s: f32,
    pub occlusion: f32,
    pub transmission_lpf_hz: f32,
    pub taps: [EarlyReflection; 6],
}

#[derive(Debug, Clone, Copy)]
pub struct ProbeInput {
    pub walls: [Option<WallHit>; 6],
    /// Offset from listener to source, expressed in world axes.
    pub source_m: [f32; 3],
    pub listener_right: [f32; 3],
    pub rays: [RayLoss; 5],
}

impl ProbeInput {
    /// Fit an axis-aligned box and reflect the source in each hit plane.
    pub fn estimate(self) -> Option<KlangAcousticProbeData> {
        let source = self.source_m;
        let right = self.listener_right;
        if !finite(&source)
            || !finite(&right)
            || dot(source, source) > 1e8
            || (dot(right, right) - 1.0).abs() > 0.001
        {
            return None;
        }
        let direct = dot(source, source).sqrt();
        let path = Occlusion::from_rays(self.rays)?;
        let mut probe = KlangAcousticProbeData {
            distance_m: [0.0; 6],
            absorption_1k: [1.0; 6],
            volume_m3: 0.0,
            rt60_s: 0.2,
            occlusion: path.factor,
            transmission_lpf_hz: path.lpf_hz,
            taps: [EarlyReflection::default(); 6],
        };
        for (i, wall) in self.walls.into_iter().enumerate() {
            let Some(hit) = wall else { continue };
            let h = hit.distance_m;
            let alpha = hit.absorption_1k;
            let scatter = hit.scattering;
            if !(0.05..=40.0).contains(&h)
                || !(0.0..=1.0).contains(&alpha)
                || !(0.0..=1.0).contains(&scatter)
            {
                return None;
            }
            probe.distance_m[i] = h;
            probe.absorption_1k[i] = alpha;
            let n = AXES[i];
            let gap = h - dot(source, n);
            if gap <= 0.0 {
                continue;
            }
            let image = core::array::from_fn(|j| source[j] + 2.0 * gap * n[j]);
            let length = dot(image, image).sqrt();
            let delay_s = (length - direct) / SOUND_SPEED_MPS;
            if !(0.001..=0.120).contains(&delay_s) {
                continue;
            }
            probe.taps[i] = EarlyReflection {
                delay_s,
                gain: 0.3 * ((1.0 - alpha) * (1.0 - scatter)).sqrt() * (1.0 + direct)
                    / (1.0 + length),
                pan: (dot(image, right) / length).clamp(-1.0, 1.0),
            };
        }
        if self.walls.iter().all(Option::is_some) {
            let [xp, xn, yp, yn, zp, zn] = probe.distance_m;
            let (x, y, z) = (xp + xn, yp + yn, zp + zn);
            probe.volume_m3 = x * y * z;
            let area = 2.0 * (x * y + x * z + y * z);
            let absorbed: f32 = [y * z, y * z, x * z, x * z, x * y, x * y]
                .into_iter()
                .zip(probe.absorption_1k)
                .map(|(s, a)| s * a)
                .sum();
            let mean = (absorbed / area).clamp(0.001, 0.999);
            let loss = if mean < 0.2 { mean } else { -(-mean).ln_1p() };
            probe.rt60_s = (0.161 * probe.volume_m3 / (area * loss)).clamp(0.2, 12.0);
        }
        Some(probe)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomPreset {
    OutdoorYard,
    TimberLivingRoom,
    TiledBathroom,
    ConcreteGarage,
    AtticWood,
    Hallway,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomSettings {
    pub rt60_s: f32,
    pub predelay_s: f32,
    pub damping_hz: f32,
    pub late_send: f32,
    pub early_gain: f32,
}

impl RoomPreset {
    pub const fn settings(self) -> RoomSettings {
        let (rt60_s, predelay_s, damping_hz, late_send, early_gain) = match self {
            Self::OutdoorYard => (0.2, 0.032, 9000.0, 0.025, 0.18),
            Self::TimberLivingRoom => (0.52, 0.012, 4600.0, 0.18, 0.45),
            Self::TiledBathroom => (1.38, 0.005, 9200.0, 0.34, 0.68),
            Self::ConcreteGarage => (2.15, 0.021, 6600.0, 0.31, 0.62),
            Self::AtticWood => (0.37, 0.008, 3500.0, 0.13, 0.38),
            Self::Hallway => (1.05, 0.016, 5800.0, 0.24, 0.56),
        };
        RoomSettings {
            rt60_s,
            predelay_s,
            damping_hz,
            late_send,
            early_gain,
        }
    }
}

impl RoomSettings {
    /// Signed distance to the portal increases from self into next.
    pub fn doorway(self, next: Self, distance_m: f32) -> Option<Self> {
        let valid = |s: Self| {
            (0.2..=12.0).contains(&s.rt60_s)
                && (0.0..=0.2).contains(&s.predelay_s)
                && (180.0..=OPEN_LPF_HZ).contains(&s.damping_hz)
                && (0.0..=1.0).contains(&s.late_send)
                && (0.0..=1.0).contains(&s.early_gain)
        };
        if !distance_m.is_finite() || !valid(self) || !valid(next) {
            return None;
        }
        if distance_m <= -1.0 {
            return Some(self);
        }
        if distance_m >= 1.0 {
            return Some(next);
        }
        let t = 0.5 * (distance_m + 1.0);
        let w = t * t * (3.0 - 2.0 * t);
        let lerp = |a: f32, b: f32| a + (b - a) * w;
        let log_lerp = |a: f32, b: f32| lerp(a.ln(), b.ln()).exp();
        Some(Self {
            rt60_s: log_lerp(self.rt60_s, next.rt60_s),
            predelay_s: lerp(self.predelay_s, next.predelay_s),
            damping_hz: log_lerp(self.damping_hz, next.damping_hz),
            late_send: lerp(self.late_send, next.late_send),
            early_gain: lerp(self.early_gain, next.early_gain),
        })
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceRate {
    Hz16000 = 16_000,
    Hz24000 = 24_000,
    Hz48000 = 48_000,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceFx {
    Clean,
    WalkieTalkie,
    TinCan,
}

#[derive(Debug, Clone, Copy)]
pub struct VoiceInput {
    pub rate: VoiceRate,
    pub gate: bool,
    pub fx: VoiceFx,
}

impl VoiceInput {
    /// Input frames consumed per output sample before any rate matching.
    pub fn step(self, engine_hz: u32) -> Option<f64> {
        dsp::rate(engine_hz)?;
        Some(self.rate as u32 as f64 / engine_hz as f64)
    }

    pub const fn frames_10ms(self) -> usize {
        self.rate as usize / 100
    }
}

/// Meter payload for a single seat. Zero pitch indicates unvoiced input.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VoiceEnvelope {
    pub seat: u32,
    pub generation: u32,
    pub end_sample: u64,
    pub rms: f32,
    pub peak: f32,
    pub pitch_hz: f32,
    pub pitch_confidence: f32,
    pub speaking: bool,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    fn cues(azimuth_deg: f32, elevation_deg: f32) -> BinauralCues {
        HrtfParams {
            azimuth_deg,
            elevation_deg,
            distance_m: 0.5,
            head_radius_m: 0.096,
        }
        .cues()
        .unwrap()
    }

    fn cube(alpha: f32) -> ProbeInput {
        ProbeInput {
            walls: [Some(WallHit {
                distance_m: 2.0,
                absorption_1k: alpha,
                scattering: 0.2,
            }); 6],
            source_m: [0.0; 3],
            listener_right: AXES[0],
            rays: [RayLoss::default(); 5],
        }
    }

    #[test]
    fn compact_probe_offsets() {
        type P = KlangAcousticProbeData;
        assert_eq!(align_of::<P>(), 4);
        assert_eq!(size_of::<EarlyReflection>(), 12);
        assert_eq!(size_of::<P>(), 136);
        assert_eq!(offset_of!(P, absorption_1k), 24);
        assert_eq!(offset_of!(P, volume_m3), 48);
        assert_eq!(offset_of!(P, rt60_s), 52);
        assert_eq!(offset_of!(P, occlusion), 56);
        assert_eq!(offset_of!(P, transmission_lpf_hz), 60);
        assert_eq!(offset_of!(P, taps), 64);
    }

    #[test]
    fn woodworth_sign_shadow_and_elevation() {
        let (l, r) = (cues(-90.0, 0.0), cues(90.0, 0.0));
        assert_eq!(l.itd_s, -r.itd_s);
        assert!((0.000719..=MAX_ITD_S).contains(&r.itd_s));
        assert_eq!(r.shadow_db, [-16.0, 0.0]);
        assert_eq!(l.shadow_db, [0.0, -16.0]);
        let (up, down) = (cues(90.0, 90.0), cues(90.0, -90.0));
        assert!(up.itd_s.abs() < 1e-8 && down.itd_s.abs() < 1e-8);
        assert!(up.pinna_peak_hz > down.pinna_peak_hz && up.pinna_notch_hz > down.pinna_notch_hz);
        assert!(cues(180.0, 0.0).pinna_notch_hz < cues(0.0, 0.0).pinna_notch_hz);
        assert!(l.near_bass_db > 0.0);
    }

    #[test]
    fn fractional_delay_and_speaker_power() {
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            assert!((hermite([-1.0, 0.0, 1.0, 2.0], t) - t).abs() < 1e-6);
            let [l, r] = speaker_gains(2.0 * t - 1.0, 0.95).unwrap();
            assert!((l * l + r * r - 1.0).abs() < 2e-6);
        }
        assert_eq!(hermite([f32::NAN; 4], 0.0), 0.0);
    }

    #[test]
    fn attenuation_and_air_are_monotonic() {
        for curve in [
            Rolloff::Log,
            Rolloff::InverseSquare,
            Rolloff::Custom(core::array::from_fn(|i| 1.0 - i as f32 / 31.0)),
        ] {
            let d = DistanceParams {
                near_m: 1.0,
                far_m: 101.0,
                curve,
                air_loss_db_per_m_at_8k: 0.08,
            };
            let mut previous = d.evaluate(0.0).unwrap();
            assert_eq!(previous.gain, 1.0);
            for i in 1..=101 {
                let p = d.evaluate(i as f32).unwrap();
                assert!(p.gain <= previous.gain && p.air_lpf_hz <= previous.air_lpf_hz);
                previous = p;
            }
            assert_eq!(previous.gain, 0.0);
            assert!(previous.air_lpf_hz < 4000.0);
            assert!(d.evaluate(f32::NAN).is_none());
        }
    }

    #[test]
    fn doppler_approach_recession_and_smoothing() {
        assert_eq!(doppler(50.0, 50.0, 1.0, 0.1), Some(1.0));
        assert!(doppler(0.0, -10.0, 1.0, 0.01).unwrap() > 1.0);
        assert!(doppler(0.0, 10.0, 1.0, 0.01).unwrap() < 1.0);
        assert!((doppler(300.0, -300.0, 1.0, 0.03).unwrap() - 1.63212).abs() < 1e-5);
        assert_eq!(doppler(-300.0, 300.0, 1.0, 1.0), Some(0.5));
    }

    #[test]
    fn occlusion_uses_energy_and_two_bands() {
        let mut rays = [RayLoss::default(); 5];
        let clear = Occlusion::from_rays(rays).unwrap();
        assert_eq!(
            clear,
            Occlusion {
                factor: 0.0,
                lpf_hz: OPEN_LPF_HZ
            }
        );
        rays[0] = RayLoss {
            db_1k: 20.0,
            db_4k: 40.0,
        };
        let edge = Occlusion::from_rays(rays).unwrap();
        assert!((edge.factor - (1.0 - 0.505_f32.sqrt())).abs() < 1e-6);
        let wall = Occlusion::from_rays([rays[0]; 5]).unwrap();
        assert!((wall.factor - 0.9).abs() < 1e-6);
        assert!((wall.lpf_hz - 402.015).abs() < 0.01);
        assert!(edge.factor < wall.factor && edge.lpf_hz > wall.lpf_hz);
    }

    #[test]
    fn cube_sabine_eyring_and_mirror_geometry() {
        let p = cube(0.1).estimate().unwrap();
        assert_eq!(p.volume_m3, 64.0);
        assert!((p.rt60_s - 0.161 * 64.0 / 9.6).abs() < 1e-5);
        assert!((p.taps[0].delay_s - 4.0 / 343.0).abs() < 1e-6);
        assert_eq!((p.taps[0].pan, p.taps[1].pan), (1.0, -1.0));
        assert!(
            (cube(0.3).estimate().unwrap().rt60_s - 0.161 * 64.0 / (-96.0 * 0.7_f32.ln())).abs()
                < 1e-5
        );
        let mut off = cube(0.1);
        off.source_m = [1.0, 0.0, 0.0];
        let q = off.estimate().unwrap();
        assert!((q.taps[0].delay_s - 2.0 / 343.0).abs() < 1e-6);
        assert!(q.taps[0].gain > q.taps[1].gain);
    }

    #[test]
    fn open_room_and_invalid_inputs() {
        let mut scene = cube(0.0);
        scene.walls[2] = None;
        let p = scene.estimate().unwrap();
        assert_eq!((p.volume_m3, p.rt60_s), (0.0, 0.2));
        assert_eq!(p.taps[2], EarlyReflection::default());
        scene.source_m[0] = f32::INFINITY;
        assert!(scene.estimate().is_none());
        assert!(cube(-1.0).estimate().is_none());
        assert!(cube(f32::NAN).estimate().is_none());
    }

    #[test]
    fn doorway_endpoints_midpoint_and_reversal() {
        use RoomPreset::*;
        for pair in [
            OutdoorYard,
            TimberLivingRoom,
            ConcreteGarage,
            TiledBathroom,
            Hallway,
            AtticWood,
        ]
        .windows(2)
        {
            let (a, b) = (pair[0].settings(), pair[1].settings());
            assert_eq!(a.doorway(b, -1.0), Some(a));
            assert_eq!(a.doorway(b, 1.0), Some(b));
            let mid = a.doorway(b, 0.0).unwrap();
            assert!((mid.rt60_s - (a.rt60_s * b.rt60_s).sqrt()).abs() < 1e-5);
            assert!(
                (a.doorway(b, 0.4).unwrap().rt60_s - b.doorway(a, -0.4).unwrap().rt60_s).abs()
                    < 1e-5
            );
        }
    }

    #[test]
    fn pcm_10ms_packets_preserve_duration() {
        for rate in [VoiceRate::Hz16000, VoiceRate::Hz24000, VoiceRate::Hz48000] {
            let input = VoiceInput {
                rate,
                gate: true,
                fx: VoiceFx::Clean,
            };
            for output in [44_100, 48_000, 96_000] {
                assert!(
                    (input.frames_10ms() as f64 / input.step(output).unwrap()
                        - output as f64 / 100.0)
                        .abs()
                        < 1e-8
                );
            }
            assert!(input.step(0).is_none());
        }
    }
}
