use crate::{HrtfParams, dsp::*, hermite, speaker_gains};

#[derive(Clone, Copy, Debug)]
pub enum OutputMode {
    Headphones,
    Speakers { width: f32 },
}

/// Slew the actual cues. +179 to -179 degrees thus crosses the rear seam
/// without swinging through the front. The pinna and bass stages are common
/// to both ears and need only one filter history each.
#[derive(Debug)]
pub struct BinauralPanner {
    fs: f32,
    // 139 samples maximum ITD at 192 kHz, two base samples and cubic
    // support. A wrapping byte keeps every read within the inline ring.
    delay: [f32; 256],
    pos: u8,
    ramp: Ramp<14>,
    bass: f32,
    bass_pole: f32,
    notch: Eq,
    presence: Eq,
    shadow: [f32; 2],
    started: bool,
}

fn coeff(fs: f32, params: HrtfParams, mode: OutputMode) -> Option<[f32; 14]> {
    let c = params.cues()?;
    let (mix, width) = match mode {
        OutputMode::Headphones => (1., 1.),
        OutputMode::Speakers { width } => (0., width),
    };
    let [l, r] = speaker_gains(c.lateral, width)?;
    let [sl, sr] = c.shadow_db.map(|v| 10.0_f32.powf(v / 20.));
    let [n0, n1, n2] = peak(fs, c.pinna_notch_hz, 3., -10.);
    let [p0, p1, p2] = peak(fs, c.pinna_peak_hz, 1.3, 4.);
    Some([
        c.itd_s * fs,
        sl,
        sr,
        pole(fs, c.shadow_corner_hz),
        10.0_f32.powf(c.near_bass_db / 20.) - 1.,
        n0,
        n1,
        n2,
        p0,
        p1,
        p2,
        mix,
        l,
        r,
    ])
}

impl BinauralPanner {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let init = coeff(
            fs,
            HrtfParams {
                azimuth_deg: 0.,
                elevation_deg: 0.,
                distance_m: 1.,
                head_radius_m: 0.0875,
            },
            OutputMode::Headphones,
        )?;
        Some(Self {
            fs,
            delay: [0.; 256],
            pos: 0,
            ramp: Ramp::new(init),
            bass: 0.,
            bass_pole: pole(fs, 180.),
            notch: Eq::default(),
            presence: Eq::default(),
            shadow: [0.; 2],
            started: false,
        })
    }

    /// The initial pose applies immediately. Subsequent changes, including
    /// speaker/headphone switches, take 10 ms.
    pub fn set_params(&mut self, params: HrtfParams, mode: OutputMode) -> Option<()> {
        let target = coeff(self.fs, params, mode)?;
        if self.started {
            self.ramp.set(target, (self.fs * 0.01) as u32);
        } else {
            self.ramp = Ramp::new(target);
        }
        Some(())
    }

    /// Write direct sound only. Returns None without consuming samples on
    /// unequal lengths.
    pub fn process(&mut self, mono: &[f32], stereo: &mut [[f32; 2]]) -> Option<()> {
        if mono.len() != stereo.len() {
            return None;
        }
        self.started |= !mono.is_empty();
        for (&sample, out) in mono.iter().zip(stereo) {
            let dry = input(sample);
            let [itd, sl, sr, a, boost, n0, n1, n2, p0, p1, p2, mix, l, r] = self.ramp.next();
            self.pos = self.pos.wrapping_sub(1);
            if mix == 0. {
                // Expire headphone history while bypassed. Otherwise a
                // switch back could replay a stale transient at the far ear.
                self.delay[self.pos as usize] = 0.;
                self.notch = Eq::default();
                self.presence = Eq::default();
                self.shadow = [0.; 2];
                self.bass = 0.;
                *out = [clean(dry * l), clean(dry * r)];
                continue;
            }
            let x = dry + boost * low(&mut self.bass, dry, self.bass_pole);
            let x = self.notch.tick(x, [n0, n1, n2]);
            self.delay[self.pos as usize] = self.presence.tick(x, [p0, p1, p2]);
            let near_idx = self.pos.wrapping_add(2);
            let near = self.delay[near_idx as usize];
            let n = itd.abs() as u8;
            let offset = near_idx.wrapping_add(n);
            let far = hermite(
                [
                    self.delay[offset.wrapping_sub(1) as usize],
                    self.delay[offset as usize],
                    self.delay[offset.wrapping_add(1) as usize],
                    self.delay[offset.wrapping_add(2) as usize],
                ],
                itd.abs() - n as f32,
            );
            let (left, right) = if itd > 0. { (far, near) } else { (near, far) };
            let left = sl * left + (1. - sl) * low(&mut self.shadow[0], left, a);
            let right = sr * right + (1. - sr) * low(&mut self.shadow[1], right, a);
            *out = [
                clean(mix * left + (1. - mix) * dry * l),
                clean(mix * right + (1. - mix) * dry * r),
            ];
        }
        Some(())
    }
}
