use crate::{
    EarlyReflection, KlangAcousticProbeData, OPEN_LPF_HZ, RoomPreset, RoomSettings, dsp::*,
    speaker_gains,
};

/// Longest way of a reflection behind the direct sound, in seconds.
pub const MAX_TAP_S: f32 = 0.120;
/// Input below this is silence.
const SILENCE: f32 = 1e-7;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tap {
    delay: usize,
    frac: f32,
    gains: [f32; 2],
}

type Matrix = [Tap; 6];

/// What the line held at the taps.
fn read(line: &Line, taps: &Matrix, count: usize) -> Planar {
    let mut wet = [[0f32; BLOCK]; 2];
    for tap in taps {
        if tap.gains == [0.; 2] {
            continue;
        }
        let past = line.read(tap.delay, count);
        let pairs = past.iter().zip(past.iter().skip(1));
        let [left, right] = &mut wet;
        for ((l, r), (old, new)) in left.iter_mut().zip(right).zip(pairs) {
            let x = new + tap.frac * (old - new);
            *l += x * tap.gains[0];
            *r += x * tap.gains[1];
        }
    }
    wet
}

/// Six early image paths in parallel with the direct sound. One mono history
/// per emitter, with two read matrices during a 25 ms transition. Coalescing
/// updates keeps both work and memory bounded during a fast probe scan.
#[derive(Debug)]
pub struct EarlyReflectionEngine {
    fs: f32,
    line: Line,
    current: Matrix,
    next: Matrix,
    latest: Matrix,
    fade: u32,
    duration: u32,
    room: RoomSettings,
    /// Early gain and late send on their way to those of the room.
    gain: [f32; 2],
    /// Samples since the last sound went in, up to the length of the line.
    quiet: usize,
    longest: usize,
    started: bool,
}

impl EarlyReflectionEngine {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let room = RoomPreset::OutdoorYard.settings();
        let longest = (MAX_TAP_S * fs).ceil() as usize + 1;
        Some(Self {
            fs,
            line: Line::new(longest),
            current: Default::default(),
            next: Default::default(),
            latest: Default::default(),
            fade: 0,
            // Whole blocks, so that a transition ends with one.
            duration: ((0.025 * fs) as u32).next_multiple_of(BLOCK as u32),
            room,
            gain: [room.early_gain, room.late_send],
            quiet: longest,
            longest,
            started: false,
        })
    }

    /// Bytes of its delay memory.
    pub fn heap_bytes(&self) -> usize {
        self.line.heap_bytes()
    }

    /// Forgets what it heard. The next taps apply immediately.
    pub fn reset(&mut self) {
        if self.quiet < self.longest {
            self.line.clear();
            self.quiet = self.longest;
        }
        self.current = Default::default();
        self.next = Default::default();
        self.latest = Default::default();
        self.fade = 0;
        self.gain = [self.room.early_gain, self.room.late_send];
        self.started = false;
    }

    /// Reflections of past sounds are still to be heard.
    pub fn is_ringing(&self) -> bool {
        let reach = |taps: &Matrix| {
            let audible = taps.iter().filter(|tap| tap.gains != [0.; 2]);
            audible.map(|tap| tap.delay + 2).max().unwrap_or(0)
        };
        let reach = [&self.current, &self.next, &self.latest].map(reach);
        self.quiet < reach.into_iter().fold(0, usize::max)
            && (self.gain[0] != 0. || self.room.early_gain != 0.)
    }

    /// Use ProbeInput::estimate to compute image delays and gains from wall
    /// distances and absorption. Explicit portal blends override late settings.
    /// With no zone, an open probe retains its valid taps and yard ambience.
    pub fn set_probe(
        &mut self,
        probe: KlangAcousticProbeData,
        zone: Option<RoomSettings>,
    ) -> Option<()> {
        if !(0.0..=512_000.).contains(&probe.volume_m3)
            || !(0.2..=12.).contains(&probe.rt60_s)
            || !(0.0..=1.0).contains(&probe.occlusion)
            || !(180.0..=OPEN_LPF_HZ).contains(&probe.transmission_lpf_hz)
            || probe.distance_m.iter().any(|d| !(0.0..=40.).contains(d))
            || probe.absorption_1k.iter().any(|a| !(0.0..=1.0).contains(a))
            || probe.taps.iter().any(|t| {
                *t != Default::default()
                    && (!(0.001..=MAX_TAP_S).contains(&t.delay_s)
                        || !(0.0..=1.).contains(&t.gain)
                        || !(-1.0..=1.0).contains(&t.pan))
            })
        {
            return None;
        }
        let room = match zone {
            Some(settings) => settings.doorway(settings, -1.)?,
            None if probe.volume_m3 == 0. => RoomPreset::OutdoorYard.settings(),
            None => RoomSettings {
                rt60_s: probe.rt60_s,
                ..RoomPreset::TimberLivingRoom.settings()
            },
        };
        self.room = room;
        self.set_taps(probe.taps, room.early_gain);
        Some(())
    }

    /// Taps of any origin and their common gain. Values that make no sense are brought into range,
    /// and a tap that comes too late is silent.
    pub fn set_taps(&mut self, taps: [EarlyReflection; 6], early_gain: f32) {
        let mut matrix = Matrix::default();
        for (tap, t) in matrix.iter_mut().zip(taps) {
            let delay = t.delay_s * self.fs;
            if !(0.0..=MAX_TAP_S).contains(&t.delay_s) || t.gain == 0. {
                continue;
            }
            tap.delay = delay as usize;
            tap.frac = delay.fract();
            let gain = clean(t.gain).clamp(-4., 4.);
            tap.gains = speaker_gains(t.pan, 1.)
                .unwrap_or_default()
                .map(|v| v * gain);
        }
        self.room.early_gain = clean(early_gain).clamp(0., 4.);
        self.latest = matrix;
        if !self.started {
            self.current = matrix;
            self.gain = [self.room.early_gain, self.room.late_send];
        } else if self.fade == 0 {
            self.transition();
        }
    }

    pub fn room(&self) -> RoomSettings {
        self.room
    }

    fn transition(&mut self) {
        if self.current != self.latest {
            self.next = self.latest;
            self.fade = self.duration;
        }
    }

    /// Add reflections to an existing stereo mix. Optionally add the mono
    /// late send to a shared bus for one subsequent LateReverb pass.
    pub fn process(
        &mut self,
        mono: &[f32],
        stereo: &mut [[f32; 2]],
        mut send: Option<&mut [f32]>,
    ) -> Option<()> {
        if mono.len() != stereo.len() || send.as_ref().is_some_and(|s| s.len() != mono.len()) {
            return None;
        }
        let mut done = 0;
        while done < mono.len() {
            // A transition ends with a block.
            let most = match self.fade as usize {
                0 => BLOCK,
                left => left.min(BLOCK),
            };
            let part = done..mono.len().min(done + most);
            let mono = &mono[part.clone()];
            let mut wet = [[0.; BLOCK]; 2];
            let [_, late] = self.block(mono, &mut wet);
            let [left, right] = &wet;
            for ((out, l), r) in stereo[part.clone()].iter_mut().zip(left).zip(right) {
                *out = [clean(clean(out[0]) + l), clean(clean(out[1]) + r)];
            }
            if let Some(send) = &mut send {
                for (i, (bus, x)) in send[part.clone()].iter_mut().zip(mono).enumerate() {
                    *bus = clean(clean(*bus) + input(*x) * (late[0] + late[1] * i as f32));
                }
            }
            done = part.end;
        }
        Some(())
    }

    /// The reflections alone, for a whole block.
    pub fn process_block(&mut self, mono: &[f32; BLOCK], out: &mut Planar) {
        *out = [[0.; BLOCK]; 2];
        self.block(mono, out);
    }

    /// Adds the reflections to `wet`. Returns the early gain and the late send at the first sample
    /// and their change per sample.
    fn block(&mut self, mono: &[f32], wet: &mut Planar) -> [[f32; 2]; 2] {
        self.started |= !mono.is_empty();
        let count = mono.len();
        let mut x = [0f32; BLOCK];
        for (x, sample) in x.iter_mut().zip(mono) {
            *x = input(*sample);
        }
        let loud = x.iter().fold(0u32, |n, x| n + u32::from(x.abs() > SILENCE));
        self.quiet = if loud > 0 {
            0
        } else {
            (self.quiet + count).min(self.longest)
        };
        self.line.push(x.get(..count).unwrap_or(&x));

        // 100 ms to the settings of the room.
        let targets = [self.room.early_gain, self.room.late_send];
        let mut slopes = [[0f32; 2]; 2];
        let hold = (-(count as f32) / (0.1 * self.fs)).exp();
        for ((slope, gain), target) in slopes.iter_mut().zip(&mut self.gain).zip(targets) {
            let from = *gain;
            let to = target + (from - target) * hold;
            *gain = if (to - target).abs() < 1e-5 {
                target
            } else {
                to
            };
            let step = (*gain - from) / count.max(1) as f32;
            *slope = [from + step, step];
        }

        if self.is_ringing() || loud > 0 {
            let [[early, early_step], _] = slopes;
            let now = read(&self.line, &self.current, count);
            if self.fade > 0 {
                // Both matrices are heard, with weights that add up to one.
                let next = read(&self.line, &self.next, count);
                let step = 1. / self.duration.max(1) as f32;
                let start = 1. - self.fade.saturating_sub(1) as f32 * step;
                for ((wet, now), next) in wet.iter_mut().zip(&now).zip(&next) {
                    for (i, ((y, a), b)) in wet.iter_mut().zip(now).zip(next).enumerate() {
                        let t = i as f32;
                        *y += (a + (b - a) * (start + step * t)) * (early + early_step * t);
                    }
                }
            } else {
                for (wet, now) in wet.iter_mut().zip(&now) {
                    for (i, (y, x)) in wet.iter_mut().zip(now).enumerate() {
                        *y += x * (early + early_step * i as f32);
                    }
                }
            }
        }
        if self.fade > 0 {
            self.fade = self.fade.saturating_sub(count as u32);
            if self.fade == 0 {
                self.current = self.next;
                self.transition();
            }
        }
        slopes
    }
}

/// Optional shared FDN-8 for hosts without a late bus. The orthogonal
/// Householder feedback matrix costs one sum and one subtraction per line.
#[derive(Debug)]
pub struct LateReverb {
    fs: f32,
    pre: History,
    predelay: usize,
    next: usize,
    latest: usize,
    left: u32,
    fade: u32,
    lines: [History; 8],
    lengths: [usize; 8],
    gain: [f32; 8],
    target: [f32; 8],
    lp: [f32; 8],
    damp: f32,
    target_damp: f32,
    slew: f32,
    started: bool,
}

impl LateReverb {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let lengths = [1429., 1559., 1699., 1867., 2027., 2203., 2381., 2591.]
            .map(|n| (n * fs / 48000.).round() as usize);
        let mut reverb = Self {
            fs,
            pre: History::new((0.2 * fs).ceil() as usize),
            predelay: 0,
            next: 0,
            latest: 0,
            left: 0,
            fade: (0.1 * fs) as u32,
            lines: lengths.map(History::new),
            lengths,
            gain: [0.; 8],
            target: [0.; 8],
            lp: [0.; 8],
            damp: 0.,
            target_damp: 0.,
            slew: 1. - (-1. / (0.1 * fs)).exp(),
            started: false,
        };
        reverb.set_room(RoomPreset::OutdoorYard.settings())?;
        Some(reverb)
    }

    pub fn set_room(&mut self, room: RoomSettings) -> Option<()> {
        room.doorway(room, -1.)?;
        self.target = self
            .lengths
            .map(|n| 0.001_f32.powf(n as f32 / (room.rt60_s * self.fs)));
        self.target_damp = pole(self.fs, room.damping_hz);
        self.latest = (room.predelay_s * self.fs).round() as usize;
        if !self.started {
            self.gain = self.target;
            self.damp = self.target_damp;
            self.predelay = self.latest;
        }
        Some(())
    }

    pub fn process(&mut self, send: &[f32], stereo: &mut [[f32; 2]]) -> Option<()> {
        if send.len() != stereo.len() {
            return None;
        }
        self.started |= !send.is_empty();
        for (&sample, out) in send.iter().zip(stereo) {
            self.pre.push(input(sample));
            let mut x = self.pre.get(self.predelay);
            if self.left == 0 && self.predelay != self.latest {
                self.next = self.latest;
                self.left = self.fade;
            }
            if self.left > 0 {
                self.left -= 1;
                x += (self.pre.get(self.next) - x) * (1. - self.left as f32 / self.fade as f32);
                if self.left == 0 {
                    self.predelay = self.next;
                }
            }
            self.damp += self.slew * (self.target_damp - self.damp);
            let mut y = [0.; 8];
            for (i, v) in y.iter_mut().enumerate() {
                self.gain[i] += self.slew * (self.target[i] - self.gain[i]);
                let delayed = self.lines[i].get(self.lengths[i] - 1);
                *v = low(&mut self.lp[i], delayed, self.damp);
            }
            let twice_mean = 0.25 * y.iter().sum::<f32>();
            for (i, line) in self.lines.iter_mut().enumerate() {
                line.push(0.35355338 * x + self.gain[i] * (y[i] - twice_mean));
            }
            let [a, b, c, d, e, f, g, h] = y;
            out[0] = clean(clean(out[0]) + 0.5 * (a - b + c - d + e - f + g - h));
            out[1] = clean(clean(out[1]) + 0.5 * (a + b - c - d - e - f + g + h));
        }
        flush(&mut self.lp);
        Some(())
    }
}
