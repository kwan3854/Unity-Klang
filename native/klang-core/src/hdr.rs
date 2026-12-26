//! HDR window (SPEC 04 section 3.4): loud sounds push quiet ones out of the way instead of clipping.
//!
//! An event says how loud it is in the world, which may be more than speakers can play. The window
//! rises with the loudest voice on its buses, and its height above the resting position is taken off
//! every voice there. What falls below its lower edge becomes virtual before it costs anything.

use crate::abi::*;
use crate::defaults;
use crate::dsp::t90_coefficient;
use crate::parts::{Desk, Extra, Outcome, check};
use crate::rt::{QUANTUM, limit, quanta};
use crate::snapshots::{Params, Target};
use crate::valid;

pub const CAPABILITIES: u32 = KLANG_CAP_HDR;

/// New settings take this long, and at least this long a window that is switched off goes on.
const RAMP_MS: f32 = 100.0;

const TOP: Target = Target::Hdr {
    field: KLANG_HDR_P_WINDOW_TOP_DB,
};
const SIZE: Target = Target::Hdr {
    field: KLANG_HDR_P_WINDOW_SIZE_DB,
};
const STRENGTH: Target = Target::Hdr {
    field: KLANG_HDR_P_STRENGTH,
};

/// Control to audio.
#[derive(Clone, Copy, Debug)]
pub enum Message {
    Configure(KlangHdrConfig),
}

/// A setting that is not in the parameter table, on its way to a new value.
#[derive(Clone, Copy, Debug)]
struct Glide {
    value: f32,
    goal: f32,
}

impl Glide {
    fn step(&mut self, left: u32) {
        self.value += (self.goal - self.value) / left.max(1) as f32;
    }
}

/// The window on the audio thread. Small enough to be there all the time.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    /// Off until configured, and again once the window has been released.
    on: bool,
    /// Switched off, but still sinking.
    leaving: bool,
    buses: u32,
    /// Resting position, height and strength, from the parameter table.
    top: f32,
    size: f32,
    strength: f32,
    highest: Glide,
    knee: Glide,
    /// Quanta left for the glides.
    left: u32,
    /// Share of the way up in one quantum.
    attack: f32,
    /// Quanta, and how many of them are left.
    hold: f32,
    held: f32,
    /// dB per quantum.
    release: f32,
    /// Loudest voice of this quantum.
    loudest: f32,
    /// Where the upper edge is: W.
    at: f32,
    /// How much of its effect the feature has: 1, unless it is being switched off.
    share: f32,
    fade: f32,
}

impl Default for Window {
    fn default() -> Self {
        let config = defaults::hdr();
        let still = |value| Glide { value, goal: value };
        Self {
            on: false,
            leaving: false,
            buses: 0,
            top: config.window_top_db,
            size: config.window_size_db,
            strength: config.strength,
            highest: still(config.max_top_db),
            knee: still(config.knee_db),
            left: 0,
            attack: 1.0,
            hold: 0.0,
            held: 0.0,
            release: 0.0,
            loudest: f32::NEG_INFINITY,
            at: config.window_top_db,
            share: 1.0,
            fade: 0.0,
        }
    }
}

impl Window {
    pub fn apply(&mut self, message: &Message, _now: u64, params: &mut Params) {
        let Message::Configure(config) = message;
        let rate = params.sample_rate();
        let per_quantum = QUANTUM as f32 / rate.max(1.0);
        let ramp = quanta(RAMP_MS, rate).max(1);
        if config.flags & KLANG_HDR_FLAG_ENABLE == 0 {
            if self.on && !self.leaving {
                self.leaving = true;
                let sinking = (self.at - self.top) / self.release.max(1e-6);
                self.fade = 1.0 / sinking.max(ramp as f32);
            }
            return;
        }
        let settings = [
            (TOP, config.window_top_db),
            (SIZE, config.window_size_db),
            (STRENGTH, config.strength),
        ];
        (self.highest.goal, self.knee.goal) = (config.max_top_db, config.knee_db);
        if self.on {
            for (target, value) in settings {
                params.set(target, value, RAMP_MS);
            }
            self.left = ramp;
            self.fade = 1.0 / ramp as f32;
        } else {
            for (target, value) in settings {
                params.jump(target, value);
            }
            self.highest.step(1);
            self.knee.step(1);
            (self.at, self.held, self.share) = (config.window_top_db, 0.0, 1.0);
        }
        (self.on, self.leaving) = (true, false);
        self.buses = config.bus_mask;
        self.attack = t90_coefficient(config.attack_ms, rate / QUANTUM as f32);
        self.hold = config.hold_ms * 0.001 / per_quantum;
        self.release = config.release_db_per_s * per_quantum;
    }

    /// Takes over top, size and strength from the parameter table. Once per quantum.
    pub fn follow(&mut self, params: &Params) {
        if self.on {
            self.top = params.get(TOP);
            self.size = params.get(SIZE);
            self.strength = params.get(STRENGTH);
        }
    }

    #[inline(always)]
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether voices on this bus take part.
    #[inline]
    pub fn covers(&self, bus: usize) -> bool {
        self.on && self.buses.checked_shr(bus as u32).unwrap_or(0) & 1 != 0
    }

    /// One voice of this quantum: its audibility plus its HDR level.
    #[inline]
    pub fn observe(&mut self, level_db: f32) {
        self.loudest = self.loudest.max(level_db);
    }

    /// Moves the window after all voices have been observed. Once per quantum.
    pub fn step(&mut self) {
        let loudest = core::mem::replace(&mut self.loudest, f32::NEG_INFINITY);
        if !self.on {
            return;
        }
        if self.left > 0 {
            self.highest.step(self.left);
            self.knee.step(self.left);
            self.left -= 1;
        }
        if self.leaving {
            self.share = (self.share - self.fade).max(0.0);
            self.at = self.top.max(self.at - self.release);
            if self.share == 0.0 && self.at <= self.top {
                (self.on, self.leaving) = (false, false);
            }
            return;
        }
        self.share = (self.share + self.fade).min(1.0);
        let goal = loudest.max(self.top).min(self.highest.value);
        if goal > self.at {
            self.at += (goal - self.at) * self.attack;
            self.held = self.hold;
        } else if self.held > 0.0 {
            self.held -= 1.0;
        } else {
            self.at = goal.max(self.at - self.release);
        }
    }

    /// Gain in dB for a voice of this HDR level and loudness, and the linear gain of the knee. A
    /// knee of 0 makes the voice virtual.
    #[inline]
    pub fn gain(&self, hdr_db: f32, level_db: f32) -> (f32, f32) {
        let knee = self.knee.value.max(1e-3);
        let above = level_db - (self.at - self.size);
        let u = limit((above + knee) / knee, 0.0, 1.0);
        let open = u * u * (3.0 - 2.0 * u);
        (
            self.share * hdr_db - self.strength * (self.at - self.top),
            1.0 - self.share * (1.0 - open),
        )
    }

    /// Upper edge of the window for `KlangEngineStats`, 0 while there is none.
    pub fn top_db(&self) -> f32 {
        if self.on { self.at } else { 0.0 }
    }
}

/// Control half.
#[derive(Debug, Default)]
pub struct Hdr {
    config: Option<KlangHdrConfig>,
    /// Clock at which the window was switched on. Older telemetry knows nothing about it.
    since: u64,
}

impl Hdr {
    /// `klang_engine_set_hdr`
    pub fn configure(&mut self, config: &KlangHdrConfig, desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangHdrConfig>(config.struct_size)?;
        check(valid::hdr(config))?;
        desk.post([Extra::Hdr(Message::Configure(*config))])?;
        if !self.is_on() {
            self.since = desk.now;
        }
        self.config = Some(*config);
        Ok(())
    }

    fn is_on(&self) -> bool {
        self.config
            .is_some_and(|config| config.flags & KLANG_HDR_FLAG_ENABLE != 0)
    }

    pub(crate) fn is_configured(&self) -> bool {
        self.config.is_some()
    }

    /// What the window takes off voices on its buses, as of the last telemetry update. Snapshots that
    /// move its settings are not in this prediction.
    pub(crate) fn outlook(&self, desk: &Desk<'_>) -> Outlook {
        let Some(config) = self.config.filter(|_| self.is_on()) else {
            return Outlook::default();
        };
        let known = desk.published.snapshot.sample_clock > self.since;
        let above = if known {
            desk.published.stats.hdr.window_top_db - config.window_top_db
        } else {
            0.0
        };
        Outlook {
            buses: config.bus_mask,
            cut_db: config.strength * above.max(0.0),
        }
    }
}

/// The window as admission sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Outlook {
    pub buses: u32,
    pub cut_db: f32,
}

impl Outlook {
    /// Loudness of a sound of this audibility and HDR level in the window.
    #[inline]
    pub fn level(&self, audibility_db: f32, hdr_db: f32, bus: u32) -> f32 {
        if self.buses.checked_shr(bus).unwrap_or(0) & 1 != 0 {
            audibility_db + hdr_db - self.cut_db
        } else {
            audibility_db
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn configured(edit: impl FnOnce(&mut KlangHdrConfig)) -> (Window, Params) {
        let mut config = defaults::hdr();
        edit(&mut config);
        let (mut window, mut params) = (Window::default(), Params::new(RATE));
        window.apply(&Message::Configure(config), 0, &mut params);
        (window, params)
    }

    fn quantum(window: &mut Window, params: &mut Params, end: u64, level: f32) {
        params.advance(end, |_| None);
        window.follow(params);
        window.observe(level);
        window.step();
    }

    /// The table of section 3.4: an explosion of 0.8 s, 24 dB above what fits.
    #[test]
    fn the_window_follows_the_formula() {
        let (mut window, mut params) = configured(|_| {});
        let dt = 64.0 / f64::from(RATE);
        let mut end = 0;
        let mut expect = |window: &mut Window, quanta: usize, level: f32, db: f64, near: f64| {
            for _ in 0..quanta {
                end += 64;
                quantum(window, &mut params, end, level);
            }
            assert!(
                (f64::from(window.top_db()) - db).abs() <= near,
                "{window:?}"
            );
        };
        let rise = |seconds: f64| 10.0 - 24.0 * 10f64.powf(-seconds / 0.01);
        expect(&mut window, 8, 10.0, rise(8.0 * dt), 1e-3);
        expect(&mut window, 7, 10.0, rise(15.0 * dt), 1e-3);
        expect(&mut window, 585, 10.0, 10.0, 1e-3);
        // 100 ms of hold are 75 quanta, then 20 dB per second.
        expect(&mut window, 75, -30.0, 10.0, 1e-3);
        expect(&mut window, 225, -30.0, 4.0, 1e-2);
        expect(&mut window, 225, -30.0, -2.0, 1e-2);
        expect(&mut window, 450, -30.0, -14.0, 1e-2);
        expect(&mut window, 100, -30.0, -14.0, 0.0);
    }

    #[test]
    fn quiet_voices_leave_through_the_knee() {
        let (mut window, mut params) = configured(|config| config.bus_mask = 1 << 3);
        assert!(window.covers(3) && !window.covers(2) && !window.covers(64));
        quantum(&mut window, &mut params, 64, -20.0);
        // At rest nothing changes: the lower edge is at -54 dB.
        assert_eq!(window.gain(0.0, -20.0), (0.0, 1.0));
        assert_eq!(window.gain(0.0, -54.0), (0.0, 1.0));
        assert_eq!(window.gain(6.0, -57.0), (6.0, 0.5));
        assert_eq!(window.gain(0.0, -60.0), (0.0, 0.0));
        assert_eq!(window.gain(0.0, f32::NEG_INFINITY).1, 0.0);
        // NaN is no loudness.
        quantum(&mut window, &mut params, 128, f32::NAN);
        assert_eq!(window.top_db(), -14.0);
    }

    #[test]
    fn switching_off_brings_every_voice_back_to_its_own_level() {
        let (mut window, mut params) = configured(|_| {});
        let mut end = 0;
        for _ in 0..200 {
            end += 64;
            quantum(&mut window, &mut params, end, 10.0);
        }
        let off = KlangHdrConfig {
            flags: 0,
            ..defaults::hdr()
        };
        window.apply(&Message::Configure(off), end, &mut params);
        let gains = |window: &Window| {
            let [(loud, a), (quiet, b)] = [window.gain(24.0, 10.0), window.gain(0.0, -80.0)];
            [loud, a, quiet, b]
        };
        let (mut last, mut quanta) = (gains(&window), 0);
        while window.is_on() {
            end += 64;
            quantum(&mut window, &mut params, end, 10.0);
            let next = gains(&window);
            for (a, b) in last.iter().zip(next) {
                assert!((a - b).abs() < 0.04, "{last:?} {next:?}");
            }
            // The explosion plays at its natural level all the time.
            assert!(next[0].abs() < 0.1, "{next:?}");
            (last, quanta) = (next, quanta + 1);
        }
        // 24 dB at 20 dB per second.
        assert!((899..=902).contains(&quanta), "{quanta}");
        assert_eq!(last, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(window.top_db(), 0.0);
    }

    #[test]
    fn new_settings_glide_for_100_ms() {
        let (mut window, mut params) = configured(|_| {});
        let config = KlangHdrConfig {
            window_top_db: -20.0,
            knee_db: 12.0,
            ..defaults::hdr()
        };
        quantum(&mut window, &mut params, 64, -40.0);
        window.apply(&Message::Configure(config), 64, &mut params);
        for index in 1..=75u32 {
            quantum(&mut window, &mut params, 64 + 64 * u64::from(index), -40.0);
            let t = index as f32 / 75.0;
            assert!((window.top + 14.0 + 6.0 * t).abs() < 1e-3);
            assert!((window.knee.value - 6.0 - 6.0 * t).abs() < 1e-3);
        }
    }
}
