//! Control-side bus graph (section 5.1): who feeds whom, which modules sit where, and an order in
//! which every bus comes after everything it depends on.

use crate::abi::*;
use crate::rt::at;

const BUSES: usize = KLANG_MAX_BUSES as usize;
const SLOTS: usize = KLANG_MAX_DSP_SLOTS as usize;
const SENDS: usize = KLANG_MAX_SENDS_PER_BUS as usize;
/// "No bus" in the compact tables.
pub const NO_BUS: u8 = u8::MAX;
const FIXED: u32 = (1 << KLANG_BUS_FIRST_CUSTOM) - 1;

/// What the audio thread needs to walk the buses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub parent: [u8; BUSES],
    /// Active buses first, each after everything that feeds it; [`NO_BUS`] past the end.
    pub order: [u8; BUSES],
    pub active: u32,
}

impl Route {
    /// Active buses in processing order. Every index is below the number of buses.
    #[inline]
    pub fn buses(&self) -> impl DoubleEndedIterator<Item = usize> + use<> {
        self.order
            .into_iter()
            .map(usize::from)
            .filter(|bus| *bus < BUSES)
    }

    #[inline]
    pub fn parent(&self, bus: usize) -> Option<usize> {
        self.parent
            .get(bus)
            .map(|parent| usize::from(*parent))
            .filter(|parent| *parent < BUSES)
    }

    /// Whether `bus` is `ancestor` or feeds it through parent links.
    pub fn is_below(&self, mut bus: usize, ancestor: usize) -> bool {
        for _ in 0..BUSES {
            if bus == ancestor {
                return true;
            }
            let Some(parent) = self.parent(bus) else {
                return false;
            };
            bus = parent;
        }
        false
    }
}

/// Module memory, shared by all buses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    Eq,
    Dynamics,
    Shaper,
    Chorus,
    Delay,
    Reverb,
}

impl Pool {
    pub const ALL: [Self; 6] = [
        Self::Eq,
        Self::Dynamics,
        Self::Shaper,
        Self::Chorus,
        Self::Delay,
        Self::Reverb,
    ];

    pub const fn capacity(self) -> usize {
        match self {
            Self::Eq | Self::Dynamics => 32,
            Self::Shaper => 16,
            Self::Chorus => 8,
            Self::Delay | Self::Reverb => 4,
        }
    }

    pub fn of(kind: u32) -> Option<Self> {
        Some(match kind {
            KLANG_DSP_EQ4 => Self::Eq,
            KLANG_DSP_COMPRESSOR | KLANG_DSP_GATE | KLANG_DSP_DUCKER => Self::Dynamics,
            KLANG_DSP_SATURATOR | KLANG_DSP_RADIO => Self::Shaper,
            KLANG_DSP_CHORUS => Self::Chorus,
            KLANG_DSP_DELAY => Self::Delay,
            KLANG_DSP_REVERB => Self::Reverb,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Send {
    to: u8,
    /// Sample at which a send faded to 0 is gone.
    closes: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Graph {
    active: u32,
    parent: [u8; BUSES],
    sends: [[Option<Send>; SENDS]; BUSES],
    keys: [[u8; SLOTS]; BUSES],
    kinds: [[u32; SLOTS]; BUSES],
}

impl Default for Graph {
    fn default() -> Self {
        let mut parent = [NO_BUS; BUSES];
        for parent in parent
            .iter_mut()
            .take(KLANG_BUS_FIRST_CUSTOM as usize)
            .skip(1)
        {
            *parent = KLANG_BUS_MASTER as u8;
        }
        Self {
            active: FIXED,
            parent,
            sends: [[None; SENDS]; BUSES],
            keys: [[NO_BUS; SLOTS]; BUSES],
            kinds: [[KLANG_DSP_NONE; SLOTS]; BUSES],
        }
    }
}

impl Graph {
    pub fn is_active(&self, bus: u32) -> bool {
        bus < KLANG_MAX_BUSES && self.active >> bus & 1 != 0
    }

    pub fn kind(&self, bus: usize, slot: usize) -> u32 {
        self.kinds
            .get(bus)
            .map_or(KLANG_DSP_NONE, |slots| at(slots, slot))
    }

    pub fn has_send(&self, bus: usize, to: usize) -> bool {
        self.sends.get(bus).is_some_and(|sends| {
            sends
                .iter()
                .flatten()
                .any(|send| usize::from(send.to) == to)
        })
    }

    fn feeds(&self, from: usize) -> u32 {
        let bit = |bus: u8| 1u32.checked_shl(u32::from(bus)).unwrap_or(0);
        let sends = self.sends[from].iter().flatten().map(|send| bit(send.to));
        let keyed = (0..BUSES).filter(|bus| self.keys[*bus].contains(&(from as u8)));
        bit(self.parent[from])
            | sends.fold(0, |mask, bit| mask | bit)
            | keyed.fold(0, |mask, bus| mask | 1 << bus)
    }

    /// Order of processing, or `None` if the graph has a cycle.
    pub fn route(&self) -> Option<Route> {
        let mut inputs = [0u32; BUSES];
        for from in (0..BUSES).filter(|bus| self.active >> bus & 1 != 0) {
            let to = self.feeds(from);
            for (bus, inputs) in inputs.iter_mut().enumerate() {
                *inputs += to >> bus & 1;
            }
        }
        let mut order = [NO_BUS; BUSES];
        let mut waiting = self.active;
        for slot in &mut order {
            if waiting == 0 {
                break;
            }
            // The highest free index first, which leaves Master for the end.
            let next = (0..BUSES)
                .rev()
                .find(|bus| waiting >> bus & 1 != 0 && inputs[*bus] == 0)?;
            waiting &= !(1 << next);
            *slot = next as u8;
            let to = self.feeds(next);
            for (bus, inputs) in inputs.iter_mut().enumerate() {
                *inputs -= to >> bus & 1;
            }
        }
        Some(Route {
            parent: self.parent,
            order,
            active: self.active,
        })
    }

    /// Applies `edit` if the result has no cycle.
    fn edit(&mut self, edit: impl FnOnce(&mut Self)) -> Result<Route, KlangStatus> {
        let mut next = self.clone();
        edit(&mut next);
        let route = next.route().ok_or(KlangStatus::InvalidArgument)?;
        *self = next;
        Ok(route)
    }

    /// Creates `bus` if needed and routes it into `parent`. A parent that does not exist yet comes
    /// in below Master, so a tree can be built in any order.
    pub fn set_parent(&mut self, bus: u32, parent: u32) -> Result<Route, KlangStatus> {
        if bus == KLANG_BUS_MASTER || bus >= KLANG_MAX_BUSES || parent >= KLANG_MAX_BUSES {
            return Err(KlangStatus::InvalidArgument);
        }
        self.edit(|graph| {
            if !graph.is_active(parent) {
                graph.parent[parent as usize] = KLANG_BUS_MASTER as u8;
            }
            graph.active |= 1 << bus | 1 << parent;
            graph.parent[bus as usize] = parent as u8;
        })
    }

    /// Finds or makes the send from `bus` to `to`. With `closes`, the send ends at that sample.
    /// Returns its index within the bus and the new route.
    pub fn set_send(
        &mut self,
        bus: u32,
        to: u32,
        closes: Option<u64>,
        now: u64,
    ) -> Result<(usize, Route), KlangStatus> {
        if !self.is_active(bus) || !self.is_active(to) || bus == to {
            return Err(KlangStatus::InvalidArgument);
        }
        for send in self.sends.as_flattened_mut() {
            if send.is_some_and(|send| send.closes.is_some_and(|at| at <= now)) {
                *send = None;
            }
        }
        let sends = &self.sends[bus as usize];
        let same = |send: &Option<Send>| send.is_some_and(|send| u32::from(send.to) == to);
        let index = sends
            .iter()
            .position(same)
            .or_else(|| sends.iter().position(Option::is_none))
            .ok_or(KlangStatus::CapacityExceeded)?;
        let route = self.edit(|graph| {
            graph.sends[bus as usize][index] = Some(Send {
                to: to as u8,
                closes,
            });
        })?;
        Ok((index, route))
    }

    /// Puts a module of `kind` into a slot, keyed by `key` or by its own input.
    pub fn set_dsp(
        &mut self,
        bus: u32,
        slot: u32,
        kind: u32,
        key: Option<u32>,
    ) -> Result<Route, KlangStatus> {
        let key_ok = key.is_none_or(|key| self.is_active(key) && key != bus);
        if !self.is_active(bus) || slot >= KLANG_MAX_DSP_SLOTS || !key_ok {
            return Err(KlangStatus::InvalidArgument);
        }
        let (bus, slot) = (bus as usize, slot as usize);
        if let Some(pool) = Pool::of(kind) {
            let used = self
                .kinds
                .iter()
                .enumerate()
                .flat_map(|(at_bus, kinds)| {
                    kinds
                        .iter()
                        .enumerate()
                        .map(move |(at_slot, kind)| (at_bus, at_slot, *kind))
                })
                .filter(|(at_bus, at_slot, kind)| {
                    Pool::of(*kind) == Some(pool) && (*at_bus, *at_slot) != (bus, slot)
                })
                .count();
            if used >= pool.capacity() {
                return Err(KlangStatus::CapacityExceeded);
            }
        }
        self.edit(|graph| {
            graph.kinds[bus][slot] = kind;
            graph.keys[bus][slot] = key.map_or(NO_BUS, |key| key as u8);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(route: &Route, bus: u32) -> usize {
        route
            .buses()
            .position(|at| at == bus as usize)
            .unwrap_or(usize::MAX)
    }

    #[test]
    fn every_bus_comes_after_what_feeds_it() {
        let mut graph = Graph::default();
        graph.set_parent(8, KLANG_BUS_SFX).unwrap();
        graph.set_parent(20, 8).unwrap();
        graph.set_send(20, KLANG_BUS_REVERB_SEND, None, 0).unwrap();
        // Music is ducked by Voice.
        let route = graph
            .set_dsp(KLANG_BUS_MUSIC, 0, KLANG_DSP_DUCKER, Some(KLANG_BUS_VOICE))
            .unwrap();
        for (first, then) in [
            (20, 8),
            (8, KLANG_BUS_SFX),
            (20, KLANG_BUS_REVERB_SEND),
            (KLANG_BUS_VOICE, KLANG_BUS_MUSIC),
            (KLANG_BUS_REVERB_SEND, KLANG_BUS_MASTER),
        ] {
            assert!(position(&route, first) < position(&route, then));
        }
        assert_eq!(route.buses().count(), 10);
        assert!(route.is_below(20, KLANG_BUS_SFX as usize));
        assert!(!route.is_below(20, KLANG_BUS_MUSIC as usize));
    }

    #[test]
    fn cycles_are_rejected_and_change_nothing() {
        let mut graph = Graph::default();
        graph.set_parent(8, 0).unwrap();
        graph.set_parent(9, 8).unwrap();
        let before = graph.route();
        assert_eq!(graph.set_parent(8, 9), Err(KlangStatus::InvalidArgument));
        assert_eq!(graph.set_parent(8, 8), Err(KlangStatus::InvalidArgument));
        // Through a send and through a key.
        assert!(graph.set_send(8, 9, None, 0).is_err());
        assert!(graph.set_dsp(9, 0, KLANG_DSP_GATE, Some(8)).is_err());
        assert!(graph.set_send(KLANG_BUS_MASTER, 9, None, 0).is_err());
        assert_eq!(graph.route(), before);
        assert!(graph.set_dsp(8, 0, KLANG_DSP_GATE, Some(9)).is_ok());
    }

    #[test]
    fn capacities_are_enforced() {
        let mut graph = Graph::default();
        for bus in 0..4 {
            graph.set_dsp(bus, 0, KLANG_DSP_REVERB, None).unwrap();
        }
        let full = Err(KlangStatus::CapacityExceeded);
        assert_eq!(graph.set_dsp(4, 0, KLANG_DSP_REVERB, None), full);
        // Replacing one in place is fine, and so is a freed one.
        graph.set_dsp(3, 0, KLANG_DSP_REVERB, None).unwrap();
        graph.set_dsp(3, 0, KLANG_DSP_NONE, None).unwrap();
        graph.set_dsp(4, 0, KLANG_DSP_REVERB, None).unwrap();

        for to in [2, 3, 4] {
            graph.set_send(1, to, None, 0).unwrap();
        }
        // The fourth send fades out until sample 500; only then is there room for another.
        graph.set_send(1, 5, Some(500), 0).unwrap();
        assert!(graph.set_send(1, 6, None, 499).is_err());
        assert_eq!(graph.set_send(1, 6, None, 500).unwrap().0, 3);
        assert!(!graph.has_send(1, 5) && graph.has_send(1, 6));
    }
}
