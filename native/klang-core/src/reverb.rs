//! FDN-8 reverb with velvet-noise diffusion (section 5.6).
//!
//! ```text
//! in ─► low cut ─► history ─┬─► 6 early taps ───────────────────────────────► × early ─┐
//!                           └─► velvet L/R ─► FDN-8 ─► velvet decorrelation ─► × late ──┴─► width
//! ```
//!
//! The shortest line is longer than a quantum at every rate and room size, so the lines are read and
//! written in blocks and only the matrix runs per sample.

use crate::abi::*;
use crate::delay::parabolic_sine;
use crate::dsp::{
    DelayLine, FDN_DELAYS_48K, StereoSvf, SvfCoefficients, SvfKind, fdn_damping, hadamard8,
    quarter_sine,
};
use crate::rt::{ANTI_DENORMAL, Block, QUANTUM, Rng, SILENCE, Stereo, at, limit};
use core::f32::consts::FRAC_1_SQRT_2;
float_math!();

const LINES: usize = 8;
const EARLY: usize = 6;
/// Longest pre-delay, early tap and diffusion in ms. All three read the same history.
const MAX_PRE_DELAY_MS: f32 = 250.0;
const MAX_TAP_MS: f32 = 120.0;
const DIFFUSION_MS: f32 = 30.0;
const VELVET: usize = 45;
const OUTPUT_MS: f32 = 10.0;
const OUTPUT_TAPS: usize = 8;
/// Crossfade between two room sizes, pre-delays or tap patterns.
const MOVE_MS: f32 = 100.0;
const MOD_MS: f32 = 0.3;
/// Lines whose length is modulated, and how fast in Hz.
const MODULATED: [(usize, f32); 4] = [(1, 0.13), (3, 0.23), (4, 0.37), (6, 0.47)];
/// Early pattern without an acoustic probe, for room size 1: delay in ms, gain, pan.
const PATTERN: [(f32, f32, f32); EARLY] = [
    (7.1, 0.42, -0.6),
    (11.3, -0.36, 0.7),
    (17.9, 0.31, -0.2),
    (23.7, -0.26, 0.35),
    (31.1, 0.21, -0.85),
    (41.3, -0.17, 0.9),
];

/// Everything that cannot move without a crossfade.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Geometry {
    lines: [f32; LINES],
    pre_delay: usize,
    taps: [(usize, [f32; 2]); EARLY],
}

/// One reverb of the pool.
#[derive(Clone, Debug)]
pub struct Reverb {
    sample_rate: f32,
    low_cut: StereoSvf,
    low_cut_target: SvfCoefficients,
    lite: Lite,
    history: [DelayLine; 2],
    lines: [DelayLine; LINES],
    damping: [f32; LINES],
    gain: [[f32; LINES]; 2],
    pole: [[f32; LINES]; 2],
    velvet: [[(usize, f32); VELVET]; 2],
    output: [DelayLine; 2],
    output_velvet: [[(usize, f32); OUTPUT_TAPS]; 2],
    geometry: Geometry,
    old: Geometry,
    wanted: Geometry,
    /// Progress of the crossfade from `old`, 1 when done.
    blend: f32,
    phases: [f32; 4],
    depth: [f32; 2],
    early: [f32; 2],
    late: [f32; 2],
    diffusion: [f32; 2],
    width: [f32; 2],
    rt60: f32,
    wet: f32,
    fresh: bool,
}

/// Seeded velvet noise: one tap of random sign per grid cell, -60 dB at the end, unit energy.
fn velvet<const N: usize>(span: f32, rng: &mut Rng) -> [(usize, f32); N] {
    let cell = span / N as f32;
    let mut taps: [(usize, f32); N] = core::array::from_fn(|index| {
        let place = 0.5 + 0.499 * rng.bipolar();
        let sign = if rng.next_u32() & 1 == 0 { 1.0 } else { -1.0 };
        let offset = (index as f32 + place) * cell;
        (offset as usize, sign * 10f32.powf(-3.0 * offset / span))
    });
    let energy: f32 = taps.iter().map(|tap| tap.1 * tap.1).sum();
    taps.iter_mut().for_each(|tap| tap.1 /= energy.sqrt());
    taps
}

impl Reverb {
    pub fn new(sample_rate: f32, seed: u32) -> Self {
        let frames = |ms: f32| (ms * 0.001 * sample_rate).ceil() as usize;
        let mut rng = Rng::new(seed);
        let history =
            || DelayLine::new(frames(MAX_PRE_DELAY_MS + MAX_TAP_MS.max(DIFFUSION_MS)) + QUANTUM);
        let through = SvfCoefficients::THROUGH;
        Self {
            sample_rate,
            low_cut: StereoSvf::new(through),
            low_cut_target: through,
            lite: Lite::new(sample_rate),
            history: [history(), history()],
            lines: FDN_DELAYS_48K
                .map(|delay| DelayLine::new((delay as f32 * sample_rate / 24_000.0) as usize + 8)),
            damping: [0.0; LINES],
            gain: [[0.0; LINES]; 2],
            pole: [[0.0; LINES]; 2],
            velvet: core::array::from_fn(|_| velvet(frames(DIFFUSION_MS) as f32, &mut rng)),
            output: core::array::from_fn(|_| DelayLine::new(frames(OUTPUT_MS) + QUANTUM)),
            output_velvet: core::array::from_fn(|_| velvet(frames(OUTPUT_MS) as f32, &mut rng)),
            geometry: Geometry::default(),
            old: Geometry::default(),
            wanted: Geometry::default(),
            blend: 1.0,
            phases: [0.0, 0.25, 0.5, 0.75],
            depth: [0.0; 2],
            early: [0.0; 2],
            late: [0.0; 2],
            diffusion: [0.0; 2],
            width: [1.0; 2],
            rt60: 1.0,
            wet: 1.0,
            fresh: true,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.history
            .iter()
            .chain(&self.lite.lines)
            .chain(&self.lines)
            .chain(&self.output)
            .map(DelayLine::heap_bytes)
            .sum()
    }

    pub fn reset(&mut self) {
        self.lite.clear();
        self.clear_full();
        self.fresh = true;
    }

    fn clear_full(&mut self) {
        let lines = self.history.iter_mut().chain(&mut self.lines);
        lines.chain(&mut self.output).for_each(DelayLine::clear);
        self.low_cut = StereoSvf::new(self.low_cut_target);
        self.damping = [0.0; LINES];
        self.blend = 1.0;
        self.geometry = self.wanted;
    }

    /// Sets the targets for the end of the next quantum. `room` is the listener's room for a reverb
    /// with `KLANG_DSP_FLAG_FOLLOW_ACOUSTICS`, which has no early reflections of its own.
    pub fn configure(&mut self, p: &[f32; 16], room: Option<&KlangAcousticState>) {
        let value = |index: u32| at(p, index as usize);
        let fs = self.sample_rate;
        let frames = |ms: f32, longest: f32| (limit(ms, 0.0, longest) * 0.001 * fs) as usize;
        let size = limit(value(KLANG_REVERB_P_ROOM_SIZE), 0.25, 2.0);
        let mut rt60 = value(KLANG_REVERB_P_RT60_S);
        let mut hf_ratio = value(KLANG_REVERB_P_HF_RATIO);
        let mut pre_delay = value(KLANG_REVERB_P_PRE_DELAY_MS);
        let mut early = value(KLANG_REVERB_P_EARLY_GAIN);
        let mut late = value(KLANG_REVERB_P_LATE_GAIN);
        let mut taps = PATTERN.map(|(ms, gain, pan)| (ms * size, gain, pan));
        if let Some(room) = room {
            rt60 = room.rt60_s;
            hf_ratio = room.hf_ratio;
            pre_delay = room.pre_delay_ms;
            late = room.late_gain;
            // Every voice brings the reflections of its own place in this room (SPEC 02 section 3).
            early = 0.0;
            taps = [(0.0, 0.0, 0.0); EARLY];
        }
        let pre_delay = frames(pre_delay, MAX_PRE_DELAY_MS);
        self.wanted = Geometry {
            lines: FDN_DELAYS_48K.map(|delay| (delay as f32 * size * fs / 48_000.0).round()),
            pre_delay,
            taps: taps.map(|(ms, gain, pan)| {
                let angle = 0.5 + 0.5 * limit(pan, -1.0, 1.0);
                let gain = limit(gain, -4.0, 4.0);
                let sides = [quarter_sine(1.0 - angle), quarter_sine(angle)];
                (
                    pre_delay + frames(ms, MAX_TAP_MS),
                    sides.map(|side| side * gain),
                )
            }),
        };
        self.rt60 = limit(rt60, 0.2, 12.0);
        self.lite.configure(
            self.rt60,
            limit(hf_ratio, 0.1, 1.0),
            fs,
            limit(late, 0.0, 4.0),
        );
        let mut mean = 0.0;
        for index in 0..LINES {
            let delay = self.wanted.lines[index];
            let (gain, pole) = fdn_damping(delay, self.rt60, limit(hf_ratio, 0.1, 1.0), fs);
            (self.gain[1][index], self.pole[1][index]) = (gain, pole);
            mean += gain * (1.0 / LINES as f32);
        }
        // White noise in gives the same power out, whatever the decay time: four lines feed each
        // side, which the factor of one half takes back.
        let level = 0.5 * (1.0 - mean * mean).max(0.0).sqrt();
        self.early[1] = limit(early, 0.0, 4.0);
        self.late[1] = limit(late, 0.0, 4.0) * level;
        self.diffusion[1] = limit(value(KLANG_REVERB_P_DIFFUSION), 0.0, 1.0);
        self.width[1] = limit(value(KLANG_REVERB_P_WIDTH), 0.0, 2.0);
        self.depth[1] = limit(value(KLANG_REVERB_P_MOD_DEPTH), 0.0, 1.0) * MOD_MS * 0.001 * fs;
        self.low_cut_target = SvfCoefficients::new(
            SvfKind::HighPass,
            value(KLANG_REVERB_P_LOW_CUT_HZ),
            0.0,
            FRAC_1_SQRT_2,
            fs,
        );
        if core::mem::take(&mut self.fresh) {
            // Nothing to glide from.
            self.geometry = self.wanted;
            self.low_cut.reset(self.low_cut_target);
            self.gain[0] = self.gain[1];
            self.pole[0] = self.pole[1];
            for pair in [
                &mut self.early,
                &mut self.late,
                &mut self.diffusion,
                &mut self.width,
                &mut self.depth,
            ] {
                pair[0] = pair[1];
            }
        }
    }

    /// Seconds after which the tail is 100 dB down.
    pub fn tail_seconds(&self) -> f32 {
        self.rt60 * (100.0 / 60.0) + 0.001 * (MAX_PRE_DELAY_MS + MAX_TAP_MS)
    }

    /// Only a transition needs both networks. Discard the outgoing history
    /// after its last audible sample, without freeing the preallocated lines.
    pub(crate) fn process_tiered(&mut self, full: [f32; 2], wet: f32, audio: &mut Stereo) {
        if full == [1.0; 2] {
            self.process(wet, audio);
        } else if full == [0.0; 2] {
            self.lite.process(wet, audio);
        } else {
            let mut other = *audio;
            self.process(wet, audio);
            self.lite.process(wet, &mut other);
            crate::mixer::crossfade(audio, &other, full[0], full[1]);
            if full[1] == 0.0 {
                self.clear_full();
            } else if full[1] == 1.0 {
                self.lite.clear();
            }
        }
    }

    pub fn process(&mut self, wet: f32, audio: &mut Stereo) {
        if self.blend >= 1.0 && self.wanted != self.geometry {
            self.old = core::mem::replace(&mut self.geometry, self.wanted);
            self.blend = 0.0;
        }
        let blend = self.blend;
        self.blend = (blend + 1000.0 * QUANTUM as f32 / (MOVE_MS * self.sample_rate)).min(1.0);
        let blending = blend < 1.0;
        let share = [blend, self.blend];

        let mut input = *audio;
        self.low_cut.process(self.low_cut_target, &mut input);
        for (line, block) in self.history.iter_mut().zip(&input) {
            line.push_block(block);
        }

        let mut early = SILENCE;
        self.early_taps(&self.geometry, share, &mut early);
        if blending {
            self.early_taps(&self.old, share.map(|t| 1.0 - t), &mut early);
        }
        let mut feed = SILENCE;
        self.diffuse(self.geometry.pre_delay, share, &mut feed);
        if blending {
            self.diffuse(self.old.pre_delay, share.map(|t| 1.0 - t), &mut feed);
        }

        let mut late = self.network(&feed, blending.then_some(share));
        for (channel, (line, taps)) in self.output.iter_mut().zip(&self.output_velvet).enumerate() {
            let block = &mut late[channel];
            line.push_block(block);
            block.fill(0.0);
            for (offset, gain) in taps {
                line.mix_block(QUANTUM + offset, *gain, block);
            }
        }

        let from_wet = core::mem::replace(&mut self.wet, wet);
        let [left, right] = audio;
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
            let ramp = |[from, to]: [f32; 2]| from + (to - from) * t;
            let (early_gain, late_gain) = (ramp(self.early), ramp(self.late));
            let x = [0, 1].map(|ch: usize| {
                early[ch & 1][index] * early_gain + late[ch & 1][index] * late_gain
            });
            let middle = 0.5 * (x[0] + x[1]);
            let side = 0.5 * (x[0] - x[1]) * ramp(self.width);
            let mix = ramp([from_wet, wet]);
            *l += (middle + side - *l) * mix;
            *r += (middle - side - *r) * mix;
        }
        self.gain[0] = self.gain[1];
        self.pole[0] = self.pole[1];
        for pair in [
            &mut self.early,
            &mut self.late,
            &mut self.diffusion,
            &mut self.width,
            &mut self.depth,
        ] {
            pair[0] = pair[1];
        }
    }

    fn early_taps(&self, geometry: &Geometry, share: [f32; 2], out: &mut Stereo) {
        let [left, right] = &self.history;
        for (delay, gains) in &geometry.taps {
            if gains[0] == 0.0 && gains[1] == 0.0 {
                continue;
            }
            let (a, b) = (left.block(QUANTUM + delay), right.block(QUANTUM + delay));
            for (channel, gain) in out.iter_mut().zip(gains) {
                for (index, (y, (a, b))) in channel.iter_mut().zip(a.iter().zip(b)).enumerate() {
                    let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
                    let fade = share[0] + (share[1] - share[0]) * t;
                    *y += 0.5 * (a + b) * gain * fade;
                }
            }
        }
    }

    /// Input of the network: a power crossfade from the plain signal to its velvet-noise smear.
    fn diffuse(&self, delay: usize, share: [f32; 2], out: &mut Stereo) {
        let smear = self.diffusion.map(quarter_sine);
        let plain = self.diffusion.map(|x| quarter_sine(1.0 - x));
        for (channel, out) in out.iter_mut().enumerate() {
            let mut diffuse: Block = [0.0; QUANTUM];
            let (Some(line), Some(taps)) = (self.history.get(channel), self.velvet.get(channel))
            else {
                continue;
            };
            if smear[0] + smear[1] > 0.0 {
                for (offset, gain) in taps {
                    line.mix_block(QUANTUM + delay + offset, *gain, &mut diffuse);
                }
            }
            let dry = line.block(QUANTUM + delay);
            for (index, (y, (dry, diffuse))) in
                out.iter_mut().zip(dry.iter().zip(&diffuse)).enumerate()
            {
                let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
                let ramp = |[from, to]: [f32; 2]| from + (to - from) * t;
                *y += (dry * ramp(plain) + diffuse * ramp(smear)) * ramp(share);
            }
        }
    }

    fn network(&mut self, feed: &Stereo, blending: Option<[f32; 2]>) -> Stereo {
        // Frame by frame, so the damping and the matrix run across all eight lines at once.
        let mut frames = [[0f32; LINES]; QUANTUM];
        let mut modulation = [None; LINES];
        for ((line, hz), phase) in MODULATED.into_iter().zip(&mut self.phases) {
            let excursion = |phase: f32, depth: f32| depth * (0.5 + 0.5 * parabolic_sine(phase));
            let start = excursion(*phase, self.depth[0]);
            *phase += hz * QUANTUM as f32 / self.sample_rate;
            *phase -= phase.floor();
            if let Some(slot) = modulation.get_mut(line)
                && self.depth != [0.0; 2]
            {
                *slot = Some([start, excursion(*phase, self.depth[1])]);
            }
        }
        for (index, line) in self.lines.iter().enumerate() {
            let modulation = at(&modulation, index);
            let current = at(&self.geometry.lines, index);
            read(line, current, modulation, index, &mut frames, None);
            if let Some(share) = blending {
                let old = at(&self.old.lines, index);
                read(line, old, modulation, index, &mut frames, Some(share));
            }
        }

        let mut out = SILENCE;
        let mut back = [[0f32; LINES]; QUANTUM];
        let step = 1.0 / QUANTUM as f32;
        let mut state = self.damping;
        let ([gain, gain_to], [pole, pole_to]) = (self.gain, self.pole);
        let [left, right] = &mut out;
        let inputs = feed[0].iter().zip(&feed[1]);
        let outputs = left.iter_mut().zip(right);
        for (index, ((x, y), ((in_l, in_r), (l, r)))) in frames
            .iter()
            .zip(&mut back)
            .zip(inputs.zip(outputs))
            .enumerate()
        {
            let t = (index + 1) as f32 * step;
            for line in 0..LINES {
                let p = pole[line] + (pole_to[line] - pole[line]) * t;
                let g = gain[line] + (gain_to[line] - gain[line]) * t;
                state[line] = g * (1.0 - p) * x[line] + p * state[line] + ANTI_DENORMAL;
            }
            // Tapped before the damping, so a short decay does not also lower the level.
            *l = x[0] - x[2] + x[4] - x[6];
            *r = x[1] - x[3] + x[5] - x[7];
            let mixed = hadamard8(state);
            for (line, (y, x)) in y.iter_mut().zip(mixed).enumerate() {
                *y = x + if line % 2 == 0 { *in_l } else { *in_r };
            }
        }
        self.damping = state;
        for (index, line) in self.lines.iter_mut().enumerate() {
            let mut block: Block = [0.0; QUANTUM];
            for (y, frame) in block.iter_mut().zip(&back) {
                *y = at(frame, index);
            }
            line.push_block(&block);
        }
        out
    }
}

/// Reads one quantum of a line into column `index` of `frames`. With `old`, crossfades from this
/// read to what is already there.
#[inline]
fn read(
    line: &DelayLine,
    delay: f32,
    modulation: Option<[f32; 2]>,
    index: usize,
    frames: &mut [[f32; LINES]; QUANTUM],
    old: Option<[f32; 2]>,
) {
    let mut block: Block = [0.0; QUANTUM];
    match modulation {
        Some([from, to]) => {
            for (n, y) in block.iter_mut().enumerate() {
                let t = (n + 1) as f32 * (1.0 / QUANTUM as f32);
                *y = line.lagrange(n, delay - (from + (to - from) * t));
            }
        }
        None => block = *line.block(delay as usize),
    }
    let index = index & (LINES - 1);
    match old {
        None => {
            for (frame, x) in frames.iter_mut().zip(&block) {
                frame[index] = *x;
            }
        }
        Some([from, to]) => {
            for (n, (frame, x)) in frames.iter_mut().zip(&block).enumerate() {
                let t = (n + 1) as f32 * (1.0 / QUANTUM as f32);
                let share = from + (to - from) * t;
                frame[index] = x + (frame[index] - x) * share;
            }
        }
    }
}

/// Four mutually prime delays at 48 kHz and an orthogonal Householder
/// reflection. Fixed lengths keep changes in room decay free of pitch shifts.
#[derive(Clone, Debug)]
struct Lite {
    lines: [DelayLine; 4],
    delays: [usize; 4],
    damping: [f32; 4],
    filters: [(f32, f32); 4],
    level: f32,
    previous: Option<[f32; 2]>,
}

impl Lite {
    fn new(rate: f32) -> Self {
        let delays = [557, 701, 883, 1069].map(|n| (n as f32 * rate / 48_000.0).round() as usize);
        Self {
            lines: delays.map(DelayLine::new),
            delays,
            damping: [0.0; 4],
            filters: [(0.0, 0.0); 4],
            level: 0.0,
            previous: None,
        }
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::clear);
        self.damping = [0.0; 4];
        self.previous = None;
    }

    fn configure(&mut self, rt60: f32, hf_ratio: f32, fs: f32, late: f32) {
        self.filters = self
            .delays
            .map(|delay| fdn_damping(delay as f32, rt60, hf_ratio, fs));
        let mean = self.filters.iter().map(|(gain, _)| *gain).sum::<f32>() * 0.25;
        self.level = late * FRAC_1_SQRT_2 * (1.0 - mean * mean).max(0.0).sqrt();
    }

    fn process(&mut self, wet: f32, audio: &mut Stereo) {
        let goal = [wet, self.level];
        let [old_wet, old_level] = self.previous.replace(goal).unwrap_or(goal);
        let read: [&Block; 4] = core::array::from_fn(|i| self.lines[i].block(self.delays[i]));
        let mut back = [[0.0; QUANTUM]; 4];
        let [left, right] = audio;
        for i in 0..QUANTUM {
            let mut sum = 0.0;
            for (line, samples) in read.iter().enumerate() {
                let (gain, pole) = self.filters[line];
                let z = &mut self.damping[line];
                *z = pole * *z + (1.0 - pole) * gain * samples[i] + ANTI_DENORMAL;
                sum += *z;
            }
            for (line, block) in back.iter_mut().enumerate() {
                let input = if line % 2 == 0 { left[i] } else { right[i] };
                block[i] = input + self.damping[line] - 0.5 * sum;
            }
            let t = (i + 1) as f32 / QUANTUM as f32;
            let level = old_level + t * (self.level - old_level);
            let share = old_wet + t * (wet - old_wet);
            left[i] += (level * (read[0][i] - read[2][i]) - left[i]) * share;
            right[i] += (level * (read[1][i] - read[3][i]) - right[i]) * share;
        }
        for (line, block) in self.lines.iter_mut().zip(&back) {
            line.push_block(block);
        }
    }
}
