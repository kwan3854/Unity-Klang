//! Rooms and portals (SPEC 04 section 6): up to two paths per voice, bent around the edges of doors.
//! The search runs on the control thread. The audio thread gets the result per voice and smooths it.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G4 fills this module in.

use crate::abi::*;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::rt::{Block, Stereo};
use crate::seat::{Part, Supply};
use crate::spatial_stage::{Curves, Listener, Placement};
use crate::valid;

/// `KLANG_CAP_PORTALS` once it works.
pub const CAPABILITIES: u32 = 0;

/// First-order shelf of one path (section 6.4): `gain * (LP + rest * (x - LP))`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    /// Pole of the low-pass in Hz.
    pub hz: f32,
    /// Share of the highs that is left, relative to the lows.
    pub rest: f32,
}

impl Shelf {
    pub const OPEN: Self = Self {
        hz: 20_000.0,
        rest: 1.0,
    };
}

/// One way from a voice to the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathState {
    /// Linear, without the distance law. 0 for a way that does not exist.
    pub gain: f32,
    pub shelf: Shelf,
    /// Unit vector from the listener to the apparent source, in world axes.
    pub direction: [f32; 3],
    /// Length of the way in metres.
    pub distance: f32,
}

impl PathState {
    pub const NONE: Self = Self {
        gain: 0.0,
        shelf: Shelf::OPEN,
        direction: [0.0, 0.0, 1.0],
        distance: 0.0,
    };
}

/// The two loudest ways of a voice, first the one that carries its position.
pub type Ways = [PathState; KLANG_MAX_VOICE_PATHS as usize];

/// Control to audio. The ways themselves travel in mailboxes that a [`PathStage`] brings along.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Sound of the second way of a voice in one quantum, filtered, with the gain of its path but not of
/// its voice.
#[derive(Clone, Copy, Debug)]
pub struct Branch {
    pub audio: Block,
    /// As in [`Placement::direction`].
    pub direction: [f32; 3],
}

/// Ways and their filters on the audio thread. There is one from the first portal on.
#[derive(Debug, Default)]
pub struct PathStage {}

impl Part for PathStage {}

impl PathStage {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    /// How the listener hears a voice whose sound comes through a portal, or `None` for one in the
    /// same room, which [`crate::spatial_stage::place`] handles. Called by `pool.rs` at control rate.
    pub fn place(
        &mut self,
        _voice: KlangVoiceId,
        _params: &KlangSpatialParams,
        _listener: &Listener,
        _room: Option<&KlangAcousticState>,
        _curves: &Curves,
    ) -> Option<Placement> {
        None
    }

    /// Filters `x`, the sound of `voice` in `lane`, for its first way, and returns the second one.
    /// Called by `spatial_stage.rs` for every lane that has a place.
    pub fn split(&mut self, _lane: usize, _voice: KlangVoiceId, _x: &mut Block) -> Option<Branch> {
        None
    }

    /// Adds a second way for both ears where no soundfield takes it.
    pub fn pan(&mut self, _lane: usize, _branch: &Branch, _direct: &mut Stereo) {}

    /// `lane` starts over with another sound.
    pub fn reset(&mut self, _lane: usize) {}
}

/// Control half: rooms, portals and the search.
#[derive(Debug)]
pub struct Paths {
    supply: Supply<PathStage>,
}

impl Paths {
    pub(crate) fn new(supply: Supply<PathStage>) -> Self {
        Self { supply }
    }

    /// `klang_portal_update`
    pub fn update_portals(&mut self, portals: &[KlangPortalDesc], _desk: &mut Desk<'_>) -> Outcome {
        check(portals.iter().all(valid::portal))?;
        Err(MISSING)
    }

    /// `klang_portal_set_openness`, both of the same length.
    pub fn set_openness(
        &mut self,
        portals: &[u32],
        openness: &[f32],
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(
            portals.iter().all(|id| valid::portal_id(*id))
                && openness.iter().all(|x| valid::openness(*x)),
        )?;
        Err(MISSING)
    }

    /// `klang_voice_set_room`, both of the same length. Voices that are gone are skipped.
    pub fn set_voice_rooms(
        &mut self,
        _voices: &[KlangVoiceId],
        rooms: &[u32],
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(rooms.iter().all(|room| valid::room(*room)))?;
        Err(MISSING)
    }

    /// `klang_listener_set_room`
    pub fn set_listener_room(&mut self, room: u32, _desk: &mut Desk<'_>) -> Outcome {
        check(valid::room(room))?;
        Err(MISSING)
    }

    /// `klang_voice_get_paths`: what the last update found, loudest first.
    pub fn paths_of(&self, voice: KlangVoiceId, desk: &Desk<'_>) -> Outcome<&[KlangPathInfo]> {
        desk.slot(voice)?;
        Err(MISSING)
    }

    /// The room a sound at `position` is in, for the prediction of its level. `named` is what the host
    /// says.
    pub fn room_of(&self, _position: [f32; 3], named: u32) -> u32 {
        named
    }

    pub fn heap_bytes(&self) -> usize {
        0
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}
