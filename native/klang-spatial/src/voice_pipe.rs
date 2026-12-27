use crate::{
    BinauralPanner, EarlyReflectionEngine, PropagationProcessor, VoiceFx, VoiceInput, dsp::*,
    hermite,
};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::sync::atomic::{
    AtomicU32,
    Ordering::{Acquire, Relaxed, Release},
};
float_math!();

pub const VOICE_CAPACITY: usize = 8192;
const MASK: usize = VOICE_CAPACITY - 1;

#[repr(align(128))]
#[derive(Debug)]
struct Cursor(AtomicU32);

/// SPSC. Only the producer writes 'write', only the pipe writes 'read'.
/// Slots are atomic for safe shared ownership. The release/acquire cursor
/// pairs publish complete prefixes, so each slot access can be relaxed.
#[derive(Debug)]
struct Ring {
    write: Cursor,
    read: Cursor,
    samples: Box<[AtomicU32]>,
}

/// Unique decoder or microphone endpoint. No Clone, no blocking, and no
/// overwriting unread PCM. Drop both endpoints off the render thread.
#[derive(Debug)]
pub struct VoiceProducer {
    ring: Arc<Ring>,
    dropped: u64,
}

impl VoiceProducer {
    pub fn push(&mut self, mono: &[f32]) -> usize {
        let mut w = self.ring.write.0.load(Relaxed);
        let used = w.wrapping_sub(self.ring.read.0.load(Acquire)) as usize;
        let n = mono.len().min(VOICE_CAPACITY.saturating_sub(used));
        for &x in &mono[..n] {
            self.ring.samples[w as usize & MASK].store(input(x).to_bits(), Relaxed);
            w = w.wrapping_add(1);
        }
        self.ring.write.0.store(w, Release);
        self.dropped = self.dropped.saturating_add((mono.len() - n) as u64);
        n
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceLevels {
    pub rms01: f32,
    pub peak01: f32,
    pub speaking: bool,
}

#[derive(Debug)]
struct Resampler {
    ring: Arc<Ring>,
    step: f64,
    rate: u32,
    read: u32,
    end: u32,
    frac: f64,
    history: [f32; 4],
    pre: [f32; 2],
    pre_pole: f32,
    primed: bool,
    last: f32,
    fade: f32,
    left: u32,
    duration: u32,
    starvation: u64,
    discarded: u64,
}

impl Resampler {
    fn queued(&self) -> u32 {
        self.end.wrapping_sub(self.read)
    }

    fn pull(&mut self) -> f32 {
        let bits = self.ring.samples[self.read as usize & MASK].load(Relaxed);
        self.read = self.read.wrapping_add(1);
        let x = f32::from_bits(bits);
        if self.pre_pole == 0. {
            return x;
        }
        let x = low(&mut self.pre[0], x, self.pre_pole);
        low(&mut self.pre[1], x, self.pre_pole)
    }

    fn reset(&mut self) {
        self.frac = 0.;
        self.pre = [0.; 2];
        self.history = [0.; 4];
        self.fade = self.last;
        self.left = self.duration;
        self.primed = false;
    }

    fn begin(&mut self) -> f64 {
        self.end = self.ring.write.0.load(Acquire);
        let prime = self.rate * 30 / 1000;
        if self.queued() > self.rate * 80 / 1000 {
            let skip = self.queued() - prime;
            self.discarded = self.discarded.saturating_add(skip as u64);
            self.read = self.read.wrapping_add(skip);
            self.reset();
        }
        let drift = 0.05 * (self.queued() as f64 / self.rate as f64 - 0.030);
        if !self.primed && self.queued() >= prime {
            self.reset();
            self.history = [0., self.pull(), self.pull(), self.pull()];
            self.primed = true;
        }
        self.step * (1. + drift.clamp(-0.005, 0.005))
    }

    fn next(&mut self, step: f64) -> f32 {
        while self.primed && self.frac >= 1. {
            if self.queued() == 0 {
                self.starvation = self.starvation.saturating_add(1);
                self.reset();
                break;
            }
            self.history.rotate_left(1);
            self.history[3] = self.pull();
            self.frac -= 1.;
        }
        let mut x = 0.;
        if self.primed {
            x = hermite(self.history, self.frac as f32);
            self.frac += step;
        }
        if self.left != 0 {
            self.left -= 1;
            x += (self.fade - x) * (self.left as f32 / self.duration as f32);
        }
        self.last = clean(x);
        self.last
    }
}

#[derive(Debug)]
struct Effects {
    mix: Ramp<2>,
    radio: [f32; 2],
    tin: [f32; 2],
    poles: [f32; 4],
    eq: [Eq; 2],
    coeff: [[f32; 3]; 2],
}

impl Effects {
    fn new(fs: f32, fx: VoiceFx) -> Self {
        Self {
            mix: Ramp::new(Self::weights(fx)),
            radio: [0.; 2],
            tin: [0.; 2],
            poles: [300., 3400., 200., 5000.].map(|hz| pole(fs, hz)),
            eq: Default::default(),
            coeff: [peak(fs, 950., 4., 6.), peak(fs, 2150., 6., 3.)],
        }
    }

    fn weights(fx: VoiceFx) -> [f32; 2] {
        match fx {
            VoiceFx::Clean => [0., 0.],
            VoiceFx::WalkieTalkie => [1., 0.],
            VoiceFx::TinCan => [0., 1.],
        }
    }

    fn flush(&mut self) {
        flush(&mut self.radio);
        flush(&mut self.tin);
        self.eq.iter_mut().for_each(Eq::flush);
    }

    fn tick(&mut self, x: f32) -> f32 {
        let [a, b, c, d] = self.poles;
        let radio = x - low(&mut self.radio[0], x, a);
        let radio = (2. * low(&mut self.radio[1], radio, b)).tanh();
        let tin = x - low(&mut self.tin[0], x, c);
        let tin = low(&mut self.tin[1], tin, d);
        let tin = self.eq[0].tick(tin, self.coeff[0]);
        let tin = self.eq[1].tick(tin, self.coeff[1]);
        let [r, t] = self.mix.next();
        clean(0.9 * ((x + r * (radio - x) + t * (tin - x)) / 0.9).tanh())
    }
}

/// Audio endpoint. Use a fresh pair for each new seat generation or rate.
/// The monitor levels are post-gate, before FX and distance.
#[derive(Debug)]
pub struct ProximityVoicePipe {
    source: Resampler,
    fs: f32,
    hp: f32,
    pole: f32,
    gate: bool,
    open: bool,
    gate_gain: f32,
    attack: f32,
    release: f32,
    energy: f32,
    count: u32,
    quiet: u32,
    fx: Effects,
    levels: VoiceLevels,
}

impl ProximityVoicePipe {
    pub fn new(sample_rate: u32, config: VoiceInput) -> Option<(VoiceProducer, Self)> {
        let step = config.step(sample_rate)?;
        let fs = rate(sample_rate)?;
        let ring = Arc::new(Ring {
            read: Cursor(AtomicU32::new(0)),
            write: Cursor(AtomicU32::new(0)),
            samples: (0..VOICE_CAPACITY).map(|_| AtomicU32::new(0)).collect(),
        });
        let producer = VoiceProducer {
            ring: ring.clone(),
            dropped: 0,
        };
        let source = Resampler {
            ring,
            step,
            rate: config.rate as u32,
            read: 0,
            end: 0,
            frac: 0.,
            history: [0.; 4],
            pre: [0.; 2],
            pre_pole: if step > 1. {
                pole(config.rate as u32 as f32, fs * 0.45)
            } else {
                0.
            },
            primed: false,
            last: 0.,
            fade: 0.,
            left: 0,
            duration: (0.005 * fs) as u32,
            starvation: 0,
            discarded: 0,
        };
        Some((
            producer,
            Self {
                source,
                fs,
                hp: 0.,
                pole: pole(fs, 80.),
                gate: config.gate,
                open: false,
                gate_gain: if config.gate { 0. } else { 1. },
                attack: 1. - (-1. / (fs * 0.005)).exp(),
                release: 1. - (-1. / (fs * 0.060)).exp(),
                energy: 0.,
                count: 0,
                quiet: 0,
                fx: Effects::new(fs, config.fx),
                levels: VoiceLevels::default(),
            },
        ))
    }

    pub fn set_fx(&mut self, fx: VoiceFx, gate: bool) {
        self.fx
            .mix
            .set(Effects::weights(fx), (self.fs * 0.010) as u32);
        self.gate = gate;
    }

    pub fn levels(&self) -> VoiceLevels {
        self.levels
    }
    pub fn starvations(&self) -> u64 {
        self.source.starvation
    }
    pub fn discarded(&self) -> u64 {
        self.source.discarded
    }

    fn gate(&mut self, x: f32) -> f32 {
        self.energy = clean(self.energy + x * x);
        self.count += 1;
        if self.count >= (0.01 * self.fs) as u32 {
            let rms_sq = self.energy / self.count as f32;
            if rms_sq > 0.00006309573 {
                self.open = true;
            }
            if rms_sq < 0.00001 {
                self.quiet = (self.quiet + 1).min(12);
                if self.quiet == 12 {
                    self.open = false;
                }
            } else {
                self.quiet = 0;
            }
            self.energy = 0.;
            self.count = 0;
        }
        if self.open || !self.gate {
            self.gate_gain += self.attack * (1. - self.gate_gain);
        } else {
            self.gate_gain = clean(self.gate_gain * (1. - self.release));
        }
        clean(x * self.gate_gain)
    }

    pub fn process(&mut self, mono: &mut [f32]) -> VoiceLevels {
        if mono.is_empty() {
            return self.levels;
        }
        let step = self.source.begin();
        let mut sum = 0.;
        let mut peak = 0.0_f32;
        for sample in mono.iter_mut() {
            let x = self.source.next(step);
            let ac = x - low(&mut self.hp, x, self.pole);
            let x = self.gate(ac);
            sum += x * x;
            peak = peak.max(x.abs());
            *sample = self.fx.tick(x);
        }
        flush(&mut self.source.pre);
        self.hp = clean(self.hp);
        self.fx.flush();
        self.source.ring.read.0.store(self.source.read, Release);
        let dt = mono.len() as f32 / self.fs;
        let slew = |old: f32, target: f32| {
            let v = target.min(1.);
            clean(v + (old - v) * (-dt / if v > old { 0.025 } else { 0.1 }).exp())
        };
        self.levels = VoiceLevels {
            rms01: slew(self.levels.rms01, (sum / mono.len() as f32).sqrt()),
            peak01: slew(self.levels.peak01, peak),
            speaking: self.open,
        };
        self.levels
    }

    /// Scratch holds post-transmission mono on return. Keep propagation
    /// velocity at zero for normal chat. The direct path overwrites stereo.
    pub fn process_spatial(
        &mut self,
        scratch: &mut [f32],
        stereo: &mut [[f32; 2]],
        send: Option<&mut [f32]>,
        propagation: &mut PropagationProcessor,
        panner: &mut BinauralPanner,
        room: &mut EarlyReflectionEngine,
    ) -> Option<VoiceLevels> {
        if scratch.len() != stereo.len() || send.as_ref().is_some_and(|s| s.len() != scratch.len())
        {
            return None;
        }
        let levels = self.process(scratch);
        propagation.process(scratch);
        panner.process(scratch, stereo)?;
        room.process(scratch, stereo, send)?;
        Some(levels)
    }
}
