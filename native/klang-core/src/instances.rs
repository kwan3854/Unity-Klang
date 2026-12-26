//! Event instances (SPEC 04 sections 1.3 and 3): polyphony, cooldown, culling and stealing, decided
//! before any voice exists. Control thread only; what an instance sounds like is in `modulation`.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G2 fills this module in.

use crate::abi::*;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::valid;

/// `KLANG_CAP_EVENT_INSTANCES` once it works.
pub const CAPABILITIES: u32 = 0;

/// Rules, groups and live instances.
#[derive(Debug, Default)]
pub struct Instances {}

impl Instances {
    /// `klang_event_define`. No rules remove the event.
    pub fn define_event(
        &mut self,
        event: u32,
        rules: Option<&KlangEventRules>,
        routes: &[KlangModRoute],
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::event(event) && routes.len() <= KLANG_MAX_ROUTES as usize)?;
        if let Some(rules) = rules {
            valid::size_of_struct::<KlangEventRules>(rules.struct_size)?;
            check(valid::event_rules(rules) && routes.iter().all(valid::route))?;
        }
        Err(MISSING)
    }

    /// `klang_polyphony_group_define`
    pub fn define_group(
        &mut self,
        group: u32,
        max_instances: u32,
        steal_policy: u32,
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::polyphony_group(group, max_instances, steal_policy))?;
        Err(MISSING)
    }

    /// `klang_instance_begin`. A refusal by the rules is `Ok` with id 0.
    pub fn begin(
        &mut self,
        desc: &KlangInstanceDesc,
        spatial: Option<&KlangSpatialParams>,
        desk: &mut Desk<'_>,
    ) -> Outcome<(KlangInstanceId, KlangAdmission)> {
        valid::size_of_struct::<KlangInstanceDesc>(desc.struct_size)?;
        check(
            valid::instance(desc)
                && desk.graph.is_active(desc.bus)
                && spatial.is_none_or(valid::spatial),
        )?;
        Err(MISSING)
    }

    /// `klang_instance_stop`
    pub fn stop(
        &mut self,
        _instance: KlangInstanceId,
        fade_ms: f32,
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::time_ms(fade_ms))?;
        Err(MISSING)
    }

    /// `klang_instance_set_rtpcs`
    pub fn set_rtpcs(
        &mut self,
        _instance: KlangInstanceId,
        values: &[KlangParamValue],
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::rtpc_values(values))?;
        Err(MISSING)
    }

    // ---- Called by `control.rs` -------------------------------------------------------------

    /// Before a voice with `KLANG_VOICE_FLAG_INSTANCE` starts. Its `user_data` was built with
    /// `KLANG_INSTANCE_VOICE`. The rules of its event may change the command, for example its priority.
    pub(crate) fn admit(&self, _command: &mut KlangVoiceCommand) -> Outcome {
        Err(KlangStatus::InvalidHandle)
    }

    /// That voice has started. `member` is its `user_data`.
    pub(crate) fn joined(&mut self, _member: u64, _voice: KlangVoiceId) {}

    /// Every event of the audio thread, in order, before the application sees it.
    pub(crate) fn observe(&mut self, _event: &KlangEvent) {}

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {}

    pub fn heap_bytes(&self) -> usize {
        0
    }
}
