//! A safe owner of an engine that reaches it only through the C ABI, as Unity does.

use klang_core::abi::*;
use klang_core::defaults;
use klang_ffi::*;
use std::ptr::null;

pub type Outcome<T = ()> = Result<T, KlangStatus>;

fn ok(status: KlangStatus) -> Outcome {
    match status {
        KlangStatus::Ok => Ok(()),
        error => Err(error),
    }
}

fn len<T>(items: &[T]) -> u32 {
    items.len() as u32
}

fn pointer<T>(item: Option<&T>) -> *const T {
    item.map_or(null(), |item| item)
}

/// Destroys its engine when dropped.
#[derive(Debug)]
pub struct Engine(KlangEngineHandle);

impl Drop for Engine {
    fn drop(&mut self) {
        klang_engine_destroy(self.0);
    }
}

/// Runs a constructor that writes an id.
fn made(create: impl FnOnce(*mut u64) -> KlangStatus) -> Outcome<u64> {
    let mut id = 0;
    ok(create(&mut id)).map(|()| id)
}

/// A clip description without loop points.
pub fn clip_desc(channels: u32, frames: usize) -> KlangClipDesc {
    KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels,
        sample_rate: 48_000,
        frame_count: frames as u64,
        ..Default::default()
    }
}

pub fn track_desc(clips: &[KlangClipId], bpm: f64) -> KlangMusicTrackDesc {
    let mut desc = KlangMusicTrackDesc {
        struct_size: size_of::<KlangMusicTrackDesc>() as u32,
        stem_count: len(clips),
        bus: KLANG_BUS_MUSIC,
        bpm,
        beats_per_bar: 4,
        beat_unit: 4,
        subdivisions: 4,
        ..Default::default()
    };
    for ((stem, gain), clip) in desc.stems.iter_mut().zip(&mut desc.stem_gain).zip(clips) {
        (*stem, *gain) = (*clip, 1.0);
    }
    desc
}

/// Plays `source` with default parameters.
pub fn play(source_kind: u32, source: u64) -> KlangVoiceCommand {
    KlangVoiceCommand {
        source_kind,
        source,
        ..defaults::voice_command()
    }
}

/// Any other command for `voice`.
pub fn order(kind: u32, voice: KlangVoiceId) -> KlangVoiceCommand {
    KlangVoiceCommand {
        kind,
        voice,
        ..defaults::voice_command()
    }
}

/// `KLANG_PARAM` of the header.
pub const fn param(target: u32, bus: u32, slot: u32, index: u32) -> u32 {
    target << 24 | bus << 16 | slot << 8 | index
}

// SAFETY of every block below: pointers come from references or slices that outlive the call, and
// lengths from those slices.
impl Engine {
    pub fn new(edit: impl FnOnce(&mut KlangEngineConfig)) -> Outcome<Self> {
        let mut config = KlangEngineConfig::default();
        // SAFETY: see above.
        ok(unsafe { klang_engine_config_default(&mut config) })?;
        edit(&mut config);
        // SAFETY: see above.
        made(|id| unsafe { klang_engine_create(&config, id) }).map(Self)
    }

    pub fn handle(&self) -> KlangEngineHandle {
        self.0
    }

    pub fn info(&self) -> Outcome<KlangEngineInfo> {
        let mut info = KlangEngineInfo::default();
        // SAFETY: see above.
        ok(unsafe { klang_engine_get_info(self.0, &mut info) }).map(|()| info)
    }

    /// Fills a stereo buffer.
    pub fn render(&self, out: &mut [f32]) -> Outcome {
        let frames = len(out) / 2;
        // SAFETY: see above.
        ok(unsafe { klang_engine_render_interleaved_f32(self.0, out.as_mut_ptr(), frames, 2) })
    }

    pub fn set_tier(&self, tier: KlangCapabilityTier) -> Outcome {
        ok(klang_engine_set_tier(self.0, tier as u32))
    }

    pub fn update(&self) -> Outcome {
        ok(klang_engine_update(self.0))
    }

    pub fn telemetry(&self) -> Outcome<KlangTelemetrySnapshot> {
        let mut snapshot = KlangTelemetrySnapshot::default();
        // SAFETY: see above.
        ok(unsafe { klang_engine_get_telemetry(self.0, &mut snapshot) }).map(|()| snapshot)
    }

    /// Fills `events` from its start and returns the part that was filled.
    pub fn poll<'a>(&self, events: &'a mut [KlangEvent]) -> Outcome<&'a [KlangEvent]> {
        let mut count = 0;
        // SAFETY: see above.
        ok(unsafe {
            klang_engine_poll_events(self.0, events.as_mut_ptr(), len(events), &mut count)
        })?;
        Ok(events.get(..count as usize).unwrap_or_default())
    }

    /// Copies `pcm`. The frame count of `desc` is corrected to what is there.
    pub fn clip(&self, desc: KlangClipDesc, pcm: &[f32]) -> Outcome<KlangClipId> {
        let desc = KlangClipDesc {
            format: KLANG_FORMAT_F32,
            flags: desc.flags & !KLANG_CLIP_FLAG_BORROW_PCM,
            frame_count: u64::from(len(pcm) / desc.channels.max(1)),
            ..desc
        };
        // SAFETY: see above.
        made(|id| unsafe { klang_clip_create(self.0, &desc, pcm.as_ptr().cast(), id) })
    }

    /// [`Self::clip`] for 16-bit samples.
    pub fn clip_i16(&self, desc: KlangClipDesc, pcm: &[i16]) -> Outcome<KlangClipId> {
        let desc = KlangClipDesc {
            format: KLANG_FORMAT_I16,
            flags: desc.flags & !KLANG_CLIP_FLAG_BORROW_PCM,
            frame_count: u64::from(len(pcm) / desc.channels.max(1)),
            ..desc
        };
        // SAFETY: see above.
        made(|id| unsafe { klang_clip_create(self.0, &desc, pcm.as_ptr().cast(), id) })
    }

    pub fn patch(&self, desc: &KlangSynthPatchDesc) -> Outcome<KlangSynthId> {
        // SAFETY: see above.
        made(|id| unsafe { klang_synth_patch_create(self.0, desc, id) })
    }

    pub fn stream(&self, channels: u32, flags: u32) -> Outcome<KlangPcmStreamId> {
        let desc = KlangPcmStreamDesc {
            struct_size: size_of::<KlangPcmStreamDesc>() as u32,
            sample_rate: 48_000,
            channels,
            flags,
            capacity_frames: 32_768,
            target_latency_ms: 40.0,
            ..Default::default()
        };
        // SAFETY: see above.
        made(|id| unsafe { klang_pcm_stream_create(self.0, &desc, id) })
    }

    /// Returns the frames written.
    ///
    /// # Safety
    /// `pcm` holds whole frames of the stream's channel count, which must be `channels`.
    pub unsafe fn feed(
        &self,
        stream: KlangPcmStreamId,
        pcm: &[f32],
        channels: u32,
    ) -> Outcome<u32> {
        let (mut written, frames) = (0, len(pcm) / channels.max(1));
        // SAFETY: the caller's contract.
        ok(unsafe {
            klang_pcm_stream_write_f32(self.0, stream, pcm.as_ptr(), frames, &mut written)
        })?;
        Ok(written)
    }

    pub fn track(
        &self,
        desc: &KlangMusicTrackDesc,
        markers: &[KlangMusicMarker],
    ) -> Outcome<KlangMusicTrackId> {
        let desc = KlangMusicTrackDesc {
            marker_count: len(markers),
            ..*desc
        };
        // SAFETY: see above.
        made(|id| unsafe { klang_music_track_create(self.0, &desc, markers.as_ptr(), id) })
    }

    pub fn play(
        &self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
    ) -> Outcome<KlangVoiceId> {
        // SAFETY: see above.
        made(|id| unsafe { klang_voice_play(self.0, command, pointer(spatial), id) })
    }

    pub fn play_modal(
        &self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        trigger: &KlangModalTrigger,
    ) -> Outcome<KlangVoiceId> {
        // SAFETY: see above.
        made(|id| unsafe { klang_voice_play_modal(self.0, command, pointer(spatial), trigger, id) })
    }

    pub fn play_continuous(
        &self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        params: &KlangContinuousSynthParams,
    ) -> Outcome<KlangVoiceId> {
        // SAFETY: see above.
        made(|id| unsafe {
            klang_voice_play_continuous(self.0, command, pointer(spatial), params, id)
        })
    }

    pub fn strike(&self, voice: KlangVoiceId, trigger: &KlangModalTrigger) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_voice_strike_modal(self.0, voice, trigger) })
    }

    pub fn set_continuous(
        &self,
        voice: KlangVoiceId,
        params: &KlangContinuousSynthParams,
    ) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_voice_set_continuous(self.0, voice, params) })
    }

    /// Moves `voices` and `params` pairwise.
    pub fn set_spatial(&self, voices: &[KlangVoiceId], params: &[KlangSpatialParams]) -> Outcome {
        let count = len(voices).min(len(params));
        // SAFETY: see above.
        ok(unsafe { klang_voice_set_spatial(self.0, voices.as_ptr(), params.as_ptr(), count) })
    }

    /// Returns how many commands were accepted.
    pub fn submit(&self, commands: &mut [KlangVoiceCommand]) -> (usize, KlangStatus) {
        let mut accepted = 0;
        let (data, count) = (commands.as_mut_ptr(), len(commands));
        // SAFETY: see above.
        let status = unsafe { klang_voice_submit(self.0, data, count, &mut accepted) };
        (accepted as usize, status)
    }

    pub fn state(&self, voice: KlangVoiceId) -> Outcome<KlangVoiceState> {
        let mut state = KlangVoiceState::default();
        // SAFETY: see above.
        ok(unsafe { klang_voice_get_state(self.0, voice, &mut state) }).map(|()| state)
    }

    pub fn set_listener(&self, listener: &KlangListenerParams) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_engine_set_listener(self.0, listener) })
    }

    pub fn set_acoustics(&self, voice: KlangVoiceId, state: &KlangAcousticState) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_engine_set_acoustic_state(self.0, voice, state) })
    }

    /// Puts all voices but the loudest `direct` into one field. Returns whether it is on.
    pub fn set_soundfield(&self, order: u32, direct: u32, reflections: u32) -> Outcome<bool> {
        let mut config = KlangSoundfieldConfig::default();
        // SAFETY: see above.
        ok(unsafe { klang_soundfield_config_default(&mut config) })?;
        config.order = order;
        config.direct_voices = direct;
        config.reflection_voices = reflections;
        // SAFETY: see above.
        ok(unsafe { klang_engine_set_soundfield(self.0, &config) }).map(|()| order > 0)
    }

    pub fn set_parent(&self, bus: KlangBusId, parent: KlangBusId) -> Outcome {
        ok(klang_bus_set_parent(self.0, bus, parent))
    }

    pub fn set_bus(&self, bus: KlangBusId, params: &KlangBusParams) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_bus_set_params(self.0, bus, params) })
    }

    pub fn set_send(&self, source: KlangBusId, destination: KlangBusId, gain: f32) -> Outcome {
        let send = KlangSendParams {
            gain,
            ramp_ms: 10.0,
            ..Default::default()
        };
        // SAFETY: see above.
        ok(unsafe { klang_bus_set_send(self.0, source, destination, &send) })
    }

    pub fn set_dsp(&self, bus: KlangBusId, slot: u32, params: &KlangDspParams) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_bus_set_dsp(self.0, bus, slot, params) })
    }

    /// Fills a rack slot with the defaults of `kind`, changed by `edit`.
    pub fn rack(
        &self,
        bus: KlangBusId,
        slot: u32,
        kind: u32,
        edit: impl FnOnce(&mut KlangDspParams),
    ) -> Outcome {
        let mut params = KlangDspParams::default();
        // SAFETY: see above.
        ok(unsafe { klang_dsp_params_default(kind, &mut params) })?;
        edit(&mut params);
        self.set_dsp(bus, slot, &params)
    }

    pub fn set_params(&self, values: &[KlangParamValue], ramp_ms: f32) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_engine_set_params(self.0, values.as_ptr(), len(values), ramp_ms) })
    }

    pub fn define_snapshot(&self, index: u32, values: &[KlangParamValue]) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_snapshot_define(self.0, index, values.as_ptr(), len(values)) })
    }

    pub fn apply_snapshot(&self, index: u32, weight: f32, duration_ms: f32) -> Outcome {
        let change = KlangSnapshotTransition {
            weight,
            duration_ms,
            curve: KLANG_FADE_S_CURVE,
            ..Default::default()
        };
        // SAFETY: see above.
        ok(unsafe { klang_snapshot_apply(self.0, index, &change) })
    }

    pub fn transition(&self, change: &KlangMusicTransition) -> Outcome {
        // SAFETY: see above.
        ok(unsafe { klang_music_transition(self.0, change) })
    }

    pub fn set_stem_gain(
        &self,
        track: KlangMusicTrackId,
        stem: u32,
        gain: f32,
        quantize: u32,
    ) -> Outcome {
        ok(klang_music_set_stem_gain(
            self.0, track, stem, gain, 20.0, quantize,
        ))
    }
}
