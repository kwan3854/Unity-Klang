use crate::{BinauralCues, HrtfParams, dsp::*, speaker_gains};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutputMode {
    Headphones,
    Speakers { width: f32 },
}

/// Samples kept from one block to the next: the longest delay between the ears at 192 kHz, two
/// samples both ears wait, and the reach of the interpolation.
const PAST: usize = 144;
/// Delay of both ears, so that the interpolation can look ahead.
const BASE: usize = 2;

// Fields of the ramp.
const ITD: usize = 0;
const SHADOW: [usize; 2] = [1, 2];
const CORNER: usize = 3;
const EQ: [usize; 7] = [4, 5, 6, 7, 8, 9, 10];
const MIX: usize = 11;
const SPEAKERS: [usize; 2] = [12, 13];

/// Slew the actual cues. +179 to -179 degrees thus crosses the rear seam
/// without swinging through the front. The pinna and bass stages are common
/// to both ears and need only one filter history each.
#[derive(Clone, Copy, Debug)]
pub struct BinauralPanner {
    fs: f32,
    /// The end of the signal behind the common stages, oldest sample first.
    past: [f32; PAST],
    ramp: Ramp<14>,
    bass: f32,
    bass_pole: f32,
    notch: Eq,
    presence: Eq,
    shadow: [f32; 2],
    /// The memory holds nothing but zeros.
    empty: bool,
    started: bool,
}

fn coeff(fs: f32, c: &BinauralCues, mode: OutputMode) -> Option<[f32; 14]> {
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

/// Reads the signal behind a delay that goes up to three samples and more, from `itd` in steps of
/// `step` per sample. `line` holds [`PAST`] samples before the block.
fn delayed(line: &[f32; 256], mut itd: f32, step: f32, ear: &mut [f32]) {
    // Newest of the four samples around the first output, without a delay between the ears.
    let mut newest = PAST - BASE + 1;
    let mut rest = ear;
    while !rest.is_empty() {
        // As long as the whole part of the delay stays, the samples are neighbours.
        let whole = itd.max(0.) as usize;
        let t = itd - whole as f32;
        let run = if step > 0. {
            (1. - t) / step
        } else if step < 0. {
            t / -step
        } else {
            f32::MAX
        };
        let run = (run as usize).saturating_add(1).min(rest.len());
        let Some((part, tail)) = rest.split_at_mut_checked(run) else {
            return;
        };
        let first = newest.saturating_sub(whole);
        let tap = |back: usize| line.get(first.saturating_sub(back)..).unwrap_or_default();
        let taps = tap(0).iter().zip(tap(1)).zip(tap(2)).zip(tap(3));
        if step == 0. {
            let [a, b, c, d] = hermite_weights(t);
            for (y, (((x0, x1), x2), x3)) in part.iter_mut().zip(taps) {
                *y = a * x0 + b * x1 + c * x2 + d * x3;
            }
        } else {
            for (i, (y, (((x0, x1), x2), x3))) in part.iter_mut().zip(taps).enumerate() {
                let [a, b, c, d] = hermite_weights(t + step * i as f32);
                *y = a * x0 + b * x1 + c * x2 + d * x3;
            }
        }
        itd += step * run as f32;
        newest += run;
        rest = tail;
    }
}

/// Weights of four samples for a cubic Hermite spline between the middle two.
#[inline(always)]
fn hermite_weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        t2 - 0.5 * (t + t3),
        1. - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2. * t2 - 1.5 * t3,
        0.5 * (t3 - t2),
    ]
}

impl BinauralPanner {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let front = BinauralCues::toward([0., 0., 1.], 1., 0.0875);
        Some(Self {
            fs,
            past: [0.; PAST],
            ramp: Ramp::new(coeff(fs, &front, OutputMode::Headphones)?),
            bass: 0.,
            bass_pole: pole(fs, 180.),
            notch: Eq::default(),
            presence: Eq::default(),
            shadow: [0.; 2],
            empty: true,
            started: false,
        })
    }

    /// Forgets what it heard. The next pose applies immediately.
    pub fn reset(&mut self) {
        self.silence();
        self.started = false;
    }

    fn silence(&mut self) {
        if !self.empty {
            self.past = [0.; PAST];
            self.notch = Eq::default();
            self.presence = Eq::default();
            self.shadow = [0.; 2];
            self.bass = 0.;
            self.empty = true;
        }
    }

    /// The initial pose applies immediately. Subsequent changes, including
    /// speaker/headphone switches, take 10 ms.
    pub fn set_params(&mut self, params: HrtfParams, mode: OutputMode) -> Option<()> {
        self.set_cues(&params.cues()?, mode)
    }

    /// [`Self::set_params`] for cues that are already known.
    pub fn set_cues(&mut self, cues: &BinauralCues, mode: OutputMode) -> Option<()> {
        let target = coeff(self.fs, cues, mode)?;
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
        let mut planar = [[0.; BLOCK]; 2];
        for (mono, stereo) in mono.chunks(BLOCK).zip(stereo.chunks_mut(BLOCK)) {
            self.block(mono, &mut planar);
            let [left, right] = &planar;
            for ((out, l), r) in stereo.iter_mut().zip(left).zip(right) {
                *out = [*l, *r];
            }
        }
        Some(())
    }

    /// [`Self::process`] for a whole block.
    pub fn process_block(&mut self, mono: &[f32; BLOCK], out: &mut Planar) {
        self.block(mono, out);
    }

    fn block(&mut self, mono: &[f32], out: &mut Planar) {
        self.started |= !mono.is_empty();
        let mut dry = [0f32; BLOCK];
        for (x, sample) in dry.iter_mut().zip(mono) {
            *x = input(*sample);
        }
        let mut done = 0;
        while let Some(dry) = dry.get(done..mono.len())
            && !dry.is_empty()
        {
            let (count, slope) = self.ramp.advance(dry.len());
            let dry = dry.get(..count).unwrap_or(dry);
            let [left, right] = out.each_mut();
            let ears = [left, right].map(|ear| ear.get_mut(done..).unwrap_or_default());
            if slope.rests(MIX, 0.) {
                // Expire headphone history while bypassed. Otherwise a
                // switch back could replay a stale transient at the far ear.
                self.silence();
                for (ear, field) in ears.into_iter().zip(SPEAKERS) {
                    for (i, (y, x)) in ear.iter_mut().zip(dry).enumerate() {
                        let [gain] = slope.at(i, [field]);
                        *y = clean(x * gain);
                    }
                }
            } else {
                self.headphones(dry, &slope, ears);
            }
            done += count.max(1);
        }
    }

    fn headphones(&mut self, dry: &[f32], slope: &Slope<14>, ears: [&mut [f32]; 2]) {
        self.empty = false;
        // Bass of near sources and the outer ear, in front of the split. Room to index with a mask.
        let mut line = [0f32; 256];
        for (to, x) in line.iter_mut().zip(&self.past) {
            *to = *x;
        }
        let (mut bass, mut notch, mut presence) = (self.bass, self.notch, self.presence);
        let after = line.iter_mut().skip(PAST);
        for ((to, x), [boost, n0, n1, n2, p0, p1, p2]) in after.zip(dry).zip(slope.walk(EQ)) {
            let x = x + boost * low(&mut bass, *x, self.bass_pole);
            let x = notch.tick(x, [n0, n1, n2]);
            *to = presence.tick(x, [p0, p1, p2]);
        }
        notch.flush();
        presence.flush();
        (self.bass, self.notch, self.presence) = (clean(bass), notch, presence);

        let [start] = slope.at(0, [ITD]);
        let [end] = slope.at(dry.len(), [ITD]);
        for (index, ear) in ears.into_iter().enumerate() {
            let ear = ear.get_mut(..dry.len()).unwrap_or_default();
            // A positive difference delays the left ear.
            let sign = if index == 0 { 1. } else { -1. };
            let (from, to) = (sign * start, sign * end);
            if from <= 0. && to <= 0. {
                for (y, x) in ear.iter_mut().zip(line.iter().skip(PAST - BASE)) {
                    *y = *x;
                }
            } else if from >= 0. && to >= 0. {
                delayed(&line, from, sign * slope.step[ITD], ear);
            } else {
                // The source crosses the middle.
                for (i, y) in ear.iter_mut().enumerate() {
                    let [itd] = slope.at(i, [ITD]);
                    let itd = (sign * itd).max(0.);
                    let whole = itd as usize;
                    let [a, b, c, d] = hermite_weights(itd - whole as f32);
                    let first = (PAST - BASE + 1 + i).wrapping_sub(whole);
                    let tap = |back: usize| line[first.wrapping_sub(back) & 255];
                    *y = a * tap(0) + b * tap(1) + c * tap(2) + d * tap(3);
                }
            }
            let shadow = &mut self.shadow[index & 1];
            let field = SHADOW[index & 1];
            if slope.rests(field, 1.) {
                // The near ear hears everything.
                *shadow = ear.last().copied().unwrap_or(*shadow);
            } else {
                let mut dark = *shadow;
                for (y, [clear, corner]) in ear.iter_mut().zip(slope.walk([field, CORNER])) {
                    low(&mut dark, *y, corner);
                    *y = dark + clear * (*y - dark);
                }
                *shadow = clean(dark);
            }
            if !slope.rests(MIX, 1.) {
                let gains = slope.walk([MIX, SPEAKERS[index & 1]]);
                for ((y, x), [mix, gain]) in ear.iter_mut().zip(dry).zip(gains) {
                    *y = mix * *y + (1. - mix) * x * gain;
                }
            }
            flush(ear);
        }
        for (to, x) in self.past.iter_mut().zip(line.iter().skip(dry.len())) {
            *to = *x;
        }
    }
}
