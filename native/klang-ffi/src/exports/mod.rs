//! Functions of ABI 1.1, one file per section of the header. Each file belongs to the track that builds
//! the feature (`docs/ROADMAP_V02_SWARM.md`, section 4).
//!
//! An export checks its pointers, and the control half of its feature in `klang-core` checks the
//! values. Until the track lands, a call that passes both gets `KLANG_STATUS_NOT_IMPLEMENTED`.

mod admission;
mod live;
mod media;
mod modulation;
mod portals;
mod soundfield;

pub use admission::*;
pub use live::*;
pub use media::*;
pub use modulation::*;
pub use portals::*;
pub use soundfield::*;
