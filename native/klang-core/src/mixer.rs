//! Audio side of the bus graph and the effects rack (section 5.1).
//!
//! ```text
//! inputs ─► rack slot 0..7 ─► width/balance ─┬─► fader × mute ─┬─► parent
//!                                            └─► pre sends     └─► post sends, sidechain keys
//! ```
//!
//! Every gain is a straight line across a quantum. Whatever cannot be a line is faded: a new parent
//! or send tap for one quantum each way, a new module over 20 ms, bypass, mute and solo over 10 ms.

use crate::abi::*;
use crate::colour::{Chorus, Radio, Saturator};
use crate::delay::Delay;
use crate::dsp::HalfBand;
use crate::dynamics::Dynamics;
use crate::eq::Eq4;
use crate::field::Settled;
use crate::graph::{NO_BUS, Pool, Route};
use crate::live::Stage;
use crate::parts::Parts;
use crate::reverb::Reverb;
use crate::rt::{Block, QUANTUM, Rng, SILENCE, Stereo, at, quanta, sanitize};
use crate::snapshots::{Params, Target};
use crate::spatial_stage::Listener;
use alloc::boxed::Box;
float_math!();

const BUSES: usize = KLANG_MAX_BUSES as usize;
const SLOTS: usize = KLANG_MAX_DSP_SLOTS as usize;
const SENDS: usize = KLANG_MAX_SENDS_PER_BUS as usize;
/// Peak below which a bus input counts as silence (-140 dBFS).
const SILENT: f32 = 1e-7;
/// Kind changes crossfade over this, bypass and mute take half of it.
const MODULE_FADE_MS: f32 = 20.0;

/// Reference to one module in the pools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Module {
    kind: u32,
    index: u8,
}

/// What a slot should hold.
#[derive(Clone, Copy, Debug)]
struct Setting {
    kind: u32,
    flags: u32,
    mode: u32,
    key: u8,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    wanted: Setting,
    current: Option<Module>,
    /// Wet amount and key bus `current` last ran with.
    applied: (f32, u8),
    /// Module that is fading out, with what it last ran with.
    old: Option<(Module, f32, u8)>,
    /// Share of `current`, or of the plain signal if there is none, while `old` fades or a first
    /// module comes in.
    blend: f32,
    bypass: f32,
    dirty: bool,
    /// The module slept through a bypass and holds old audio.
    stale: bool,
    /// How long the module rings after its input ends.
    tail_quanta: u32,
}

const EMPTY_SLOT: Slot = Slot {
    wanted: Setting {
        kind: KLANG_DSP_NONE,
        flags: 0,
        mode: 0,
        key: NO_BUS,
    },
    current: None,
    applied: (0.0, NO_BUS),
    old: None,
    blend: 1.0,
    bypass: 1.0,
    dirty: false,
    stale: false,
    tail_quanta: 0,
};

#[derive(Clone, Copy, Debug)]
struct SendState {
    to: u8,
    pre: bool,
    /// Takes over once the send has faded out.
    next: Option<(u8, bool)>,
    gain: f32,
}

/// Levels of one bus since the last meter frame.
#[derive(Clone, Copy, Debug, Default)]
struct Meter {
    energy: [f32; 2],
    peak: [f32; 2],
    quanta: u32,
    reduction: f32,
    reported_silence: bool,
}

#[derive(Clone, Copy, Debug)]
struct Bus {
    flags: u32,
    /// Audible after mute and solo.
    audible: bool,
    gate: f32,
    /// Fades around a change of parent.
    link: f32,
    fader: f32,
    /// `[ll, lr, rl, rr]` of width and balance.
    matrix: [f32; 4],
    rack: f32,
    sends: [SendState; SENDS],
    slots: [Slot; SLOTS],
    /// Bit per occupied slot, so an empty rack costs nothing.
    used: u8,
    silent_quanta: u32,
    asleep: bool,
    meter: Meter,
}

const IDENTITY: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

const NEW_BUS: Bus = Bus {
    flags: 0,
    audible: true,
    gate: 1.0,
    link: 1.0,
    fader: 1.0,
    matrix: IDENTITY,
    rack: 1.0,
    sends: [SendState {
        to: NO_BUS,
        pre: false,
        next: None,
        gain: 0.0,
    }; SENDS],
    slots: [EMPTY_SLOT; SLOTS],
    used: 0,
    silent_quanta: u32::MAX,
    asleep: true,
    meter: Meter {
        energy: [0.0; 2],
        peak: [0.0; 2],
        quanta: 0,
        reduction: 0.0,
        reported_silence: false,
    },
};

/// Outside state the modules use.
#[derive(Clone, Copy, Debug)]
pub struct Surroundings<'a> {
    /// Length of a beat in samples while a music clock runs.
    pub beat: Option<f64>,
    /// Room of the listener, if it is known.
    pub room: Option<&'a KlangAcousticState>,
    pub room_changed: bool,
    /// Whose head the soundfield is turned to.
    pub listener: &'a Listener,
}

#[derive(Debug)]
struct Pools {
    full: [f32; 2],
    sample_rate: f32,
    half_band: HalfBand,
    eq: Box<[Eq4]>,
    dynamics: Box<[Dynamics]>,
    saturators: Box<[Saturator]>,
    radios: Box<[Radio]>,
    choruses: Box<[Chorus]>,
    delays: Box<[Delay]>,
    reverbs: Box<[Reverb]>,
    /// Bit per module of each pool.
    busy: [u32; Pool::ALL.len()],
}

impl Pools {
    fn new(sample_rate: f32, seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        fn fill<T>(pool: Pool, make: impl FnMut() -> T) -> Box<[T]> {
            core::iter::repeat_with(make)
                .take(pool.capacity())
                .collect()
        }
        Self {
            sample_rate,
            full: [1.0; 2],
            half_band: HalfBand::new(),
            eq: fill(Pool::Eq, Eq4::default),
            dynamics: fill(Pool::Dynamics, Dynamics::default),
            saturators: fill(Pool::Shaper, || Saturator::new(sample_rate)),
            radios: fill(Pool::Shaper, || Radio::new(sample_rate, rng.next_u32())),
            choruses: fill(Pool::Chorus, || Chorus::new(sample_rate)),
            delays: fill(Pool::Delay, || Delay::new(sample_rate)),
            reverbs: fill(Pool::Reverb, || Reverb::new(sample_rate, rng.next_u32())),
            busy: [0; Pool::ALL.len()],
        }
    }

    fn heap_bytes(&self) -> usize {
        size_of_val(&*self.eq)
            + size_of_val(&*self.dynamics)
            + size_of_val(&*self.saturators)
            + size_of_val(&*self.radios)
            + size_of_val(&*self.choruses)
            + size_of_val(&*self.delays)
            + size_of_val(&*self.reverbs)
            + self.choruses.iter().map(Chorus::heap_bytes).sum::<usize>()
            + self.delays.iter().map(Delay::heap_bytes).sum::<usize>()
            + self.reverbs.iter().map(Reverb::heap_bytes).sum::<usize>()
    }

    fn acquire(&mut self, kind: u32) -> Option<Module> {
        let pool = Pool::of(kind)?;
        let busy = self.busy.get_mut(pool as usize)?;
        let index = busy.trailing_ones();
        if index as usize >= pool.capacity() {
            return None;
        }
        *busy |= 1u32.checked_shl(index).unwrap_or(0);
        let module = Module {
            kind,
            index: index as u8,
        };
        self.reset(module);
        Some(module)
    }

    fn release(&mut self, module: Module) {
        if let Some(pool) = Pool::of(module.kind)
            && let Some(busy) = self.busy.get_mut(pool as usize)
        {
            *busy &= !1u32.checked_shl(u32::from(module.index)).unwrap_or(0);
        }
    }

    fn reset(&mut self, Module { kind, index }: Module) {
        let index = usize::from(index);
        match kind {
            KLANG_DSP_EQ4 => reset(&mut self.eq, index, Eq4::reset),
            KLANG_DSP_COMPRESSOR | KLANG_DSP_GATE | KLANG_DSP_DUCKER => {
                reset(&mut self.dynamics, index, Dynamics::reset);
            }
            KLANG_DSP_SATURATOR => reset(&mut self.saturators, index, Saturator::reset),
            KLANG_DSP_RADIO => reset(&mut self.radios, index, Radio::reset),
            KLANG_DSP_CHORUS => reset(&mut self.choruses, index, Chorus::reset),
            KLANG_DSP_DELAY => reset(&mut self.delays, index, Delay::reset),
            KLANG_DSP_REVERB => reset(&mut self.reverbs, index, Reverb::reset),
            _ => {}
        }
    }

    /// Passes new values to a module and returns how long it rings in seconds.
    fn configure(
        &mut self,
        Module { kind, index }: Module,
        setting: &Setting,
        p: &[f32; 16],
        around: &Surroundings<'_>,
        snap: bool,
    ) -> f32 {
        let index = usize::from(index);
        let fs = self.sample_rate;
        match kind {
            KLANG_DSP_EQ4 => {
                if let Some(eq) = self.eq.get_mut(index) {
                    eq.configure(setting.mode, p, fs, snap);
                }
            }
            KLANG_DSP_COMPRESSOR | KLANG_DSP_GATE | KLANG_DSP_DUCKER => {
                if let Some(dynamics) = self.dynamics.get_mut(index) {
                    dynamics.configure(kind, setting.mode, p, fs);
                }
            }
            KLANG_DSP_SATURATOR => {
                if let Some(saturator) = self.saturators.get_mut(index) {
                    saturator.configure(p);
                }
            }
            KLANG_DSP_RADIO => {
                if let Some(radio) = self.radios.get_mut(index) {
                    radio.configure(p);
                }
            }
            KLANG_DSP_CHORUS => {
                if let Some(chorus) = self.choruses.get_mut(index) {
                    chorus.configure(p);
                    return 1.0;
                }
            }
            KLANG_DSP_DELAY => {
                if let Some(delay) = self.delays.get_mut(index) {
                    delay.configure(setting.mode, p, around.beat);
                    return delay.tail_seconds();
                }
            }
            KLANG_DSP_REVERB => {
                if let Some(reverb) = self.reverbs.get_mut(index) {
                    let follow = setting.flags & KLANG_DSP_FLAG_FOLLOW_ACOUSTICS != 0;
                    reverb.configure(p, around.room.filter(|_| follow));
                    return reverb.tail_seconds();
                }
            }
            _ => {}
        }
        0.0
    }

    /// Runs a module and returns its gain reduction in dB.
    fn process(
        &mut self,
        Module { kind, index }: Module,
        wet: f32,
        audio: &mut Stereo,
        key: Option<&Stereo>,
    ) -> f32 {
        let index = usize::from(index);
        match kind {
            KLANG_DSP_EQ4 => {
                if let Some(eq) = self.eq.get_mut(index) {
                    eq.process(wet, audio);
                }
            }
            KLANG_DSP_COMPRESSOR | KLANG_DSP_GATE | KLANG_DSP_DUCKER => {
                if let Some(dynamics) = self.dynamics.get_mut(index) {
                    dynamics.process(wet, audio, key);
                    return dynamics.take_reduction() * wet;
                }
            }
            KLANG_DSP_SATURATOR => {
                if let Some(saturator) = self.saturators.get_mut(index) {
                    saturator.process(&self.half_band, wet, audio);
                }
            }
            KLANG_DSP_RADIO => {
                if let Some(radio) = self.radios.get_mut(index) {
                    radio.process(wet, audio);
                }
            }
            KLANG_DSP_CHORUS => {
                if let Some(chorus) = self.choruses.get_mut(index) {
                    chorus.process(wet, audio);
                }
            }
            KLANG_DSP_DELAY => {
                if let Some(delay) = self.delays.get_mut(index) {
                    delay.process(wet, audio);
                }
            }
            KLANG_DSP_REVERB => {
                if let Some(reverb) = self.reverbs.get_mut(index) {
                    reverb.process_tiered(self.full, wet, audio);
                }
            }
            _ => {}
        }
        0.0
    }
}

fn reset<T>(pool: &mut [T], index: usize, reset: impl FnOnce(&mut T)) {
    if let Some(module) = pool.get_mut(index) {
        reset(module);
    }
}

/// Adds `x` times a gain that moves from `gain[0]` to `gain[1]` over the quantum.
#[inline]
pub fn mix(out: &mut Stereo, x: &Stereo, [from, to]: [f32; 2]) {
    if from == 0.0 && to == 0.0 {
        return;
    }
    for (out, x) in out.iter_mut().zip(x) {
        if from == to {
            out.iter_mut().zip(x).for_each(|(y, x)| *y += x * to);
        } else {
            let step = (to - from) * (1.0 / QUANTUM as f32);
            for (index, (y, x)) in out.iter_mut().zip(x).enumerate() {
                *y += x * (from + step * (index + 1) as f32);
            }
        }
    }
}

/// The mixer on the audio thread.
#[derive(Debug)]
pub struct Mixer {
    route: Route,
    /// Takes over after one quantum, once the buses that move have faded out.
    pending: Option<Route>,
    buses: Box<[Bus; BUSES]>,
    /// Sum of the inputs of each bus, and after its turn its output.
    audio: Box<[Stereo; BUSES]>,
    pools: Pools,
    fade_step: f32,
    sample_rate: f32,
    solo_stale: bool,
    /// Non-finite samples replaced so far.
    pub sanitized: u64,
}

impl Mixer {
    pub fn new(sample_rate: f32, seed: u32, route: Route) -> Self {
        Self {
            route,
            pending: None,
            buses: Box::new([NEW_BUS; BUSES]),
            audio: Box::new([SILENCE; BUSES]),
            pools: Pools::new(sample_rate, seed),
            fade_step: 1.0 / quanta(MODULE_FADE_MS, sample_rate).max(1) as f32,
            sample_rate,
            solo_stale: false,
            sanitized: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.buses) + size_of_val(&*self.audio) + self.pools.heap_bytes()
    }

    pub fn route(&self) -> &Route {
        &self.route
    }

    pub fn set_route(&mut self, route: Route) {
        self.pending = Some(route);
    }

    pub fn set_flags(&mut self, bus: usize, flags: u32) {
        if let Some(bus) = self.buses.get_mut(bus) {
            bus.flags = flags;
            self.solo_stale = true;
        }
    }

    /// Points send `index` of `bus` at `to`.
    pub fn set_send(&mut self, bus: usize, index: usize, to: u8, pre: bool) {
        let Some(send) = self
            .buses
            .get_mut(bus)
            .and_then(|bus| bus.sends.get_mut(index))
        else {
            return;
        };
        if send.gain == 0.0 {
            (send.to, send.pre, send.next) = (to, pre, None);
        } else {
            send.next = ((send.to, send.pre) != (to, pre)).then_some((to, pre));
        }
    }

    /// Puts a module into a slot. Returns true if it replaces one of another kind, whose values the
    /// new one must not inherit.
    pub fn set_dsp(&mut self, bus: usize, slot: usize, params: &KlangDspParams) -> bool {
        let Some(bus) = self.buses.get_mut(bus) else {
            return false;
        };
        let Some(state) = bus.slots.get_mut(slot) else {
            return false;
        };
        let replaced = state.wanted.kind != params.kind;
        state.wanted = Setting {
            kind: params.kind,
            flags: params.flags,
            mode: params.mode,
            key: if params.key_bus < KLANG_MAX_BUSES {
                params.key_bus as u8
            } else {
                NO_BUS
            },
        };
        state.dirty = true;
        bus.used |= 1u8.checked_shl(slot as u32).unwrap_or(0);
        replaced
    }

    /// Input of `bus` for this quantum.
    #[inline(always)]
    pub fn input(&mut self, bus: usize) -> Option<&mut Stereo> {
        self.audio.get_mut(bus)
    }

    /// Silences all inputs.
    pub fn begin(&mut self) {
        for bus in self.route.buses() {
            if let Some(audio) = self.audio.get_mut(bus) {
                *audio = SILENCE;
            }
        }
    }

    /// Gain from the input of each bus to the end of Master, without the effects.
    pub fn chain_gains(&self, params: &Params) -> [f32; BUSES] {
        let mut chain = [0f32; BUSES];
        for bus in self.route.buses().rev() {
            let above = self
                .route
                .parent(bus)
                .map_or(1.0, |parent| at(&chain, parent));
            let audible = self.buses.get(bus).is_some_and(|bus| bus.audible);
            let gain = params.get(Target::Bus {
                bus,
                field: KLANG_BUS_P_GAIN,
            });
            if let Some(entry) = chain.get_mut(bus) {
                *entry = if audible { above * gain } else { 0.0 };
            }
        }
        chain
    }

    /// Buses that did work in the last quantum.
    pub fn awake(&self) -> u32 {
        let awake = |bus: &usize| self.buses.get(*bus).is_some_and(|bus| !bus.asleep);
        self.route.buses().filter(awake).count() as u32
    }

    fn update_solo(&mut self) {
        let flags = |bus: usize| self.buses.get(bus).map_or(0, |bus| bus.flags);
        let solo = |bus: usize| flags(bus) & KLANG_BUS_FLAG_SOLO != 0;
        let any = self.route.buses().any(solo);
        // Below a soloed bus, seen from Master down; above one, seen from the leaves up.
        let mut below = [false; BUSES];
        for bus in self.route.buses().rev() {
            let parent = self.route.parent(bus);
            let inherited = parent.is_some_and(|parent| at(&below, parent));
            if let Some(entry) = below.get_mut(bus) {
                *entry = solo(bus) || inherited;
            }
        }
        let mut above = [false; BUSES];
        for bus in self.route.buses() {
            let marked = at(&above, bus) || solo(bus);
            if let Some(entry) = self
                .route
                .parent(bus)
                .and_then(|parent| above.get_mut(parent))
            {
                *entry |= marked;
            }
        }
        let returns = [
            KLANG_BUS_REVERB_SEND as usize,
            KLANG_BUS_DELAY_SEND as usize,
        ];
        for (index, bus) in self.buses.iter_mut().enumerate() {
            let heard = !any
                || at(&below, index)
                || at(&above, index)
                || index == KLANG_BUS_MASTER as usize
                || returns.contains(&index);
            bus.audible = heard && bus.flags & KLANG_BUS_FLAG_MUTE == 0;
        }
        self.solo_stale = false;
    }

    /// Processes all buses. Afterwards [`Self::input`] of Master holds the mix.
    pub fn process(
        &mut self,
        params: &Params,
        changed: &[u8; BUSES],
        around: &Surroundings<'_>,
        parts: &mut Parts,
    ) {
        if self.solo_stale {
            self.update_solo();
        }
        self.pools.full = parts.tier.full;
        let effects = parts.tier.effects;
        let gate_step = 2.0 * self.fade_step;
        let mut keys = 0;
        if let Some(field) = parts.field.get_mut() {
            field.turn(around.listener);
            keys = self.keys();
        }
        for index in self.route.buses() {
            let Some(mut audio) = self.audio.get(index).copied() else {
                continue;
            };
            let moves = self
                .pending
                .is_some_and(|next| at(&next.parent, index) != at(&self.route.parent, index));
            let Some(bus) = self.buses.get_mut(index) else {
                continue;
            };
            let value = |field| params.get(Target::Bus { bus: index, field });
            let matrix = matrix(value(KLANG_BUS_P_WIDTH), value(KLANG_BUS_P_BALANCE));
            let old_matrix = core::mem::replace(&mut bus.matrix, matrix);
            let gate = bus.gate;
            bus.gate = approach(gate, f32::from(bus.audible), gate_step);
            bus.link = if moves { 0.0 } else { 1.0 };
            let fader = value(KLANG_BUS_P_GAIN) * bus.gate * bus.link;
            let old_fader = core::mem::replace(&mut bus.fader, fader);

            // A bus that does nothing to its sound but fade it leaves the field to its parent.
            let is_return = matches!(index as u32, KLANG_BUS_REVERB_SEND | KLANG_BUS_DELAY_SEND);
            let mut passes = false;
            if let Some(field) = parts.field.get_mut()
                && field.sounds(index)
            {
                let plain = bus.used == 0
                    && keys >> index & 1 == 0
                    && [old_matrix, matrix] == [IDENTITY; 2]
                    && !bus.sends.iter().any(|send| send.taps_fader(index, params));
                let up = self
                    .route
                    .parent(index)
                    .filter(|_| plain && (!is_return || effects == [1.0; 2]));
                let settled = field.settle(index, up, [old_fader, fader], &mut audio);
                passes = settled == Settled::Forwarded;
                // The rack takes its dry signal from here.
                if let Some(input) = self.audio.get_mut(index) {
                    *input = audio;
                }
                parts.lap(Stage::Decode);
            }
            self.rack(
                index,
                &mut audio,
                params,
                at(changed, index),
                around,
                effects,
            );
            // A bypassed return would double the dry input. Fade the entire
            // return, including pre-fader sends, before it reaches the graph.
            if is_return && effects != [1.0; 2] {
                crossfade(&mut audio, &SILENCE, effects[0], effects[1]);
            }
            let Some(bus) = self.buses.get_mut(index) else {
                continue;
            };
            // Stands for the field that went past, where one channel has to do.
            let passing = parts.field.get().filter(|_| passes);
            let plain = passing.and_then(|field| field.plain(index));
            if let Some(plain) = plain {
                bus.meter.add_plain(plain, [old_fader, fader]);
            }
            if bus.asleep {
                // Gains keep following, so waking up starts from the right place.
                if let Some(out) = self.audio.get_mut(index) {
                    *out = SILENCE;
                }
                for send in &mut bus.sends {
                    let gains = send.follow(index, params);
                    let to = usize::from(send.to);
                    if let Some(plain) = plain
                        && to != index
                        && let Some(out) = self.audio.get_mut(to)
                    {
                        send_plain(out, plain, gains, [gate, bus.gate]);
                    }
                }
                bus.meter.quanta += u32::from(passes);
                bus.asleep = !passes;
                continue;
            }
            if matrix != IDENTITY || old_matrix != IDENTITY {
                apply_matrix(&mut audio, old_matrix, matrix);
            }
            let before = audio;
            if old_fader != 1.0 || fader != 1.0 {
                audio = SILENCE;
                mix(&mut audio, &before, [old_fader, fader]);
            }
            let bad = sanitize(audio.as_flattened_mut());
            if bad > 0 {
                self.sanitized += u64::from(bad);
                for slot in &bus.slots {
                    if let Some(module) = slot.current {
                        self.pools.reset(module);
                    }
                }
            }
            bus.meter.add(&audio, !passes);
            for send in &mut bus.sends {
                let gate = if send.pre { [gate, bus.gate] } else { [1.0; 2] };
                let source = if send.pre { &before } else { &audio };
                let to = usize::from(send.to);
                let [from_gain, to_gain] = send.follow(index, params);
                if bad == 0
                    && to != index
                    && let Some(out) = self.audio.get_mut(to)
                {
                    mix(out, source, [from_gain * gate[0], to_gain * gate[1]]);
                    if let Some(plain) = plain {
                        send_plain(out, plain, [from_gain, to_gain], gate);
                    }
                }
            }
            if let Some(parent) = self.route.parent(index)
                && let Some(out) = self.audio.get_mut(parent)
            {
                mix(out, &audio, [1.0; 2]);
            }
            if let Some(out) = self.audio.get_mut(index) {
                *out = audio;
            }
        }
        if let Some(next) = self.pending.take() {
            for index in next.buses() {
                let known = self.route.active >> index & 1 != 0;
                if let Some(bus) = self.buses.get_mut(index)
                    && !known
                {
                    bus.fader = 0.0;
                }
            }
            self.route = next;
            self.solo_stale = true;
        }
        if let Some(field) = parts.field.get_mut() {
            field.end(&mut parts.stats.field);
        }
        parts.lap(Stage::Buses);
    }

    /// Buses that a module listens to, one bit each.
    fn keys(&self) -> u32 {
        let mut keys = 0;
        for bus in self.buses.iter().filter(|bus| bus.used != 0) {
            for slot in &bus.slots {
                let old = slot.old.map_or(NO_BUS, |(.., key)| key);
                for key in [slot.wanted.key, slot.applied.1, old] {
                    keys |= 1u32.checked_shl(u32::from(key)).unwrap_or(0);
                }
            }
        }
        keys
    }

    /// Runs the slots of one bus and decides whether it may sleep.
    fn rack(
        &mut self,
        index: usize,
        audio: &mut Stereo,
        params: &Params,
        changed: u8,
        around: &Surroundings<'_>,
        effects: [f32; 2],
    ) {
        // A dynamics module follows its key even while there is nothing to turn down.
        let keyed = self.buses.get(index).is_some_and(|bus| {
            bus.used != 0
                && bus.slots.iter().any(|slot| {
                    let key = self.buses.get(usize::from(slot.wanted.key));
                    slot.current.is_some() && key.is_some_and(|key| !key.asleep)
                })
        });
        let Some(bus) = self.buses.get_mut(index) else {
            return;
        };
        let peak = audio
            .as_flattened()
            .iter()
            .fold(0f32, |peak, x| peak.max(x.abs()));
        // NaN fails every comparison, so ask for silence rather than for sound.
        let quiet = peak <= SILENT;
        bus.silent_quanta = if quiet {
            bus.silent_quanta.saturating_add(1)
        } else {
            0
        };
        let tail = bus.slots.iter().map(|slot| slot.tail_quanta).max();
        bus.asleep = !keyed && bus.silent_quanta > tail.unwrap_or(0);
        let rack = f32::from(bus.flags & KLANG_BUS_FLAG_BYPASS_RACK == 0);
        let old_rack = bus.rack;
        bus.rack = approach(old_rack, rack, 2.0 * self.fade_step);
        if bus.used == 0 {
            return;
        }

        let mut used = bus.used;
        for (slot_index, slot) in bus.slots.iter_mut().enumerate() {
            let bit = 1u8.checked_shl(slot_index as u32).unwrap_or(0);
            if used & bit == 0 {
                continue;
            }
            if changed & bit != 0 {
                slot.dirty = true;
            }
            let old_blend = slot.blend;
            if let Some((module, ..)) = slot.old.filter(|_| old_blend >= 1.0) {
                self.pools.release(module);
                slot.old = None;
            }
            let (p, wet) = params.module(index, slot_index);
            let bypassed = slot.wanted.flags & KLANG_DSP_FLAG_BYPASS != 0;
            let mut snap = false;
            let kind = slot.current.map_or(KLANG_DSP_NONE, |module| module.kind);
            if old_blend >= 1.0 && kind != slot.wanted.kind {
                // If every module of the kind is taken, one of them is still fading out elsewhere.
                let next = self.pools.acquire(slot.wanted.kind);
                if slot.current.is_none() && next.is_none() {
                    if slot.wanted.kind == KLANG_DSP_NONE {
                        used &= !bit;
                    }
                    continue;
                }
                slot.old = slot
                    .current
                    .take()
                    .map(|module| (module, slot.applied.0, slot.applied.1));
                slot.current = next;
                slot.blend = 0.0;
                slot.bypass = f32::from(!bypassed);
                slot.dirty = true;
                slot.stale = false;
                snap = true;
            }
            let start = slot.blend;
            slot.blend = (start + self.fade_step).min(1.0);

            let old_bypass = slot.bypass;
            slot.bypass = approach(old_bypass, f32::from(!bypassed), 2.0 * self.fade_step);
            let follows = around.room_changed || slot.wanted.kind == KLANG_DSP_DELAY;
            if let Some(module) = slot.current
                && (slot.dirty || follows)
            {
                let tail = self.pools.configure(module, &slot.wanted, &p, around, snap);
                slot.tail_quanta = quanta((tail + 0.5) * 1000.0, self.sample_rate);
                slot.dirty = false;
            }
            // Keep edits, bypass and slot retirement live while the rack sleeps.
            // On waking, clear old histories so no frozen tail can reappear.
            if effects == [0.0; 2] {
                slot.stale = true;
                if let Some((old, ..)) = slot.old.take() {
                    self.pools.release(old);
                }
                continue;
            }
            if bus.asleep {
                continue;
            }
            let silent = old_bypass == 0.0 && slot.bypass == 0.0;
            let input = (start < 1.0 || slot.old.is_some()).then_some(*audio);
            let key = |bus: u8| {
                self.audio
                    .get(usize::from(bus))
                    .filter(|_| usize::from(bus) != index)
            };
            if let Some(module) = slot.current {
                if silent {
                    slot.stale = true;
                } else {
                    if core::mem::take(&mut slot.stale) {
                        self.pools.reset(module);
                        self.pools.configure(module, &slot.wanted, &p, around, true);
                    }
                    slot.applied = (wet * slot.bypass, slot.wanted.key);
                    let (wet, key_bus) = slot.applied;
                    let reduction = self.pools.process(module, wet, audio, key(key_bus));
                    bus.meter.reduction = bus.meter.reduction.max(reduction);
                }
            }
            if let Some(mut input) = input {
                if let Some((module, wet, key_bus)) = slot.old {
                    self.pools.process(module, wet, &mut input, key(key_bus));
                }
                crossfade(audio, &input, start, slot.blend);
            }
            if effects[1] == 0.0 {
                slot.stale = true;
            }
        }
        bus.used = used;
        if effects == [0.0; 2] {
            return;
        }
        let [start, end] = if matches!(index as u32, KLANG_BUS_REVERB_SEND | KLANG_BUS_DELAY_SEND) {
            [old_rack, bus.rack]
        } else {
            [old_rack * effects[0], bus.rack * effects[1]]
        };
        if start < 1.0 || end < 1.0 {
            // The dry signal is what the slots were given.
            let dry = self.audio.get(index).copied().unwrap_or(SILENCE);
            crossfade(audio, &dry, start, end);
        }
    }

    /// Meter of `bus` since the last call, or `None` while it stays silent.
    pub fn take_meter(&mut self, bus: usize) -> Option<KlangMeterFrame> {
        let meter = &mut self.buses.get_mut(bus)?.meter;
        let silent = meter.quanta == 0;
        if silent && meter.reported_silence {
            return None;
        }
        let frames = (meter.quanta.max(1) * QUANTUM as u32) as f32;
        let frame = KlangMeterFrame {
            bus: bus as u32,
            rms_l: (at(&meter.energy, 0) / frames).sqrt(),
            rms_r: (at(&meter.energy, 1) / frames).sqrt(),
            peak_l: at(&meter.peak, 0),
            peak_r: at(&meter.peak, 1),
            lufs_momentary: crate::dsp::SILENCE_DB,
            lufs_short_term: crate::dsp::SILENCE_DB,
            lufs_integrated: crate::dsp::SILENCE_DB,
            gain_reduction_db: meter.reduction,
            ..Default::default()
        };
        *meter = Meter {
            reported_silence: silent,
            ..Default::default()
        };
        Some(frame)
    }
}

impl SendState {
    /// It takes something from behind the fader in this quantum.
    fn taps_fader(&self, bus: usize, params: &Params) -> bool {
        let (to, pre) = match self.next {
            Some(next) if self.gain == 0.0 => next,
            _ => (self.to, self.pre),
        };
        let to = Target::Send {
            bus,
            to: usize::from(to),
        };
        !pre && self.to != NO_BUS && (self.gain != 0.0 || params.get(to) != 0.0)
    }

    /// Moves the gain to this quantum's value and returns both ends.
    #[inline]
    fn follow(&mut self, bus: usize, params: &Params) -> [f32; 2] {
        if self.to == NO_BUS {
            return [0.0; 2];
        }
        let from = self.gain;
        if let Some((to, pre)) = self.next.filter(|_| from == 0.0) {
            (self.to, self.pre, self.next) = (to, pre, None);
        }
        self.gain = if self.next.is_some() {
            0.0
        } else {
            params.get(Target::Send {
                bus,
                to: usize::from(self.to),
            })
        };
        [from, self.gain]
    }
}

/// Adds a mono sound to the input of a return.
fn send_plain(out: &mut Stereo, x: &Block, gain: [f32; 2], gate: [f32; 2]) {
    let gain = [gain[0] * gate[0], gain[1] * gate[1]];
    if gain != [0.0; 2] {
        mix(out, &[*x; 2], gain);
    }
}

impl Meter {
    /// Takes in a field that goes to the parent. It is the same on both sides and has no peak,
    /// because nobody knows yet what the ears will make of it. [`Self::add`] counts the time.
    fn add_plain(&mut self, x: &Block, [from, to]: [f32; 2]) {
        let step = (to - from) * (1.0 / QUANTUM as f32);
        let mut energy = 0.0;
        for (index, x) in x.iter().enumerate() {
            let x = x * (from + step * (index + 1) as f32);
            energy += x * x;
        }
        for sum in &mut self.energy {
            *sum += energy;
        }
        self.reported_silence = false;
    }

    #[inline]
    fn add(&mut self, audio: &Stereo, has_peak: bool) {
        for ((energy, peak), x) in self.energy.iter_mut().zip(&mut self.peak).zip(audio) {
            // Eight running sums, so the loop vectorises.
            let mut sums = [0f32; 8];
            let mut peaks = [0f32; 8];
            for x in x.as_chunks::<8>().0 {
                for ((sum, peak), x) in sums.iter_mut().zip(&mut peaks).zip(x) {
                    *sum += x * x;
                    *peak = peak.max(x.abs());
                }
            }
            *energy += sums.iter().sum::<f32>();
            if has_peak {
                *peak = peaks.iter().fold(*peak, |a, b| a.max(*b));
            }
        }
        self.quanta += 1;
        self.reported_silence = false;
    }
}

#[inline]
fn approach(from: f32, to: f32, step: f32) -> f32 {
    if from < to {
        (from + step).min(to)
    } else {
        (from - step).max(to)
    }
}

/// `[l from l, l from r, r from l, r from r]`.
pub fn matrix(width: f32, balance: f32) -> [f32; 4] {
    if width == 1.0 && balance == 0.0 {
        return IDENTITY;
    }
    let (same, other) = (0.5 * (1.0 + width), 0.5 * (1.0 - width));
    let (left, right) = ((1.0 - balance).min(1.0), (1.0 + balance).min(1.0));
    [same * left, other * left, other * right, same * right]
}

/// Mixes the channels while the gains move from `from` to `to`.
pub fn apply_matrix([left, right]: &mut Stereo, from: [f32; 4], to: [f32; 4]) {
    let step: [f32; 4] = core::array::from_fn(|i| (at(&to, i) - at(&from, i)) / QUANTUM as f32);
    for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
        let t = (index + 1) as f32;
        let gain = |i: usize| at(&from, i) + at(&step, i) * t;
        let (x, y) = (*l, *r);
        *l = x * gain(0) + y * gain(1);
        *r = x * gain(2) + y * gain(3);
    }
}

/// Blends from `other` to what is in `audio`; the share of `audio` goes from `from` to `to`.
pub(crate) fn crossfade(audio: &mut Stereo, other: &Stereo, from: f32, to: f32) {
    let step = (to - from) * (1.0 / QUANTUM as f32);
    for (audio, other) in audio.iter_mut().zip(other) {
        for (index, (y, x)) in audio.iter_mut().zip(other).enumerate() {
            *y = x + (*y - x) * (from + step * (index + 1) as f32);
        }
    }
}
