#nullable enable
using System;

namespace Klang.Native
{
    /// <summary>Forwards to the native library. The first use in a domain checks that both sides agree on the ABI.</summary>
    internal sealed unsafe partial class KlangNativeBackend : KlangBackend
    {
        internal static readonly KlangNativeBackend Instance = new KlangNativeBackend();

        /// <summary>Struct sizes in header order; klang_struct_size answers for the same index.</summary>
        internal static readonly int[] StructSizes =
        {
            sizeof(NativeEngineConfig), sizeof(NativeEngineInfo), sizeof(NativeClipDesc), sizeof(NativePcmStreamDesc),
            sizeof(NativeSynthPatchDesc), sizeof(NativeVoiceCommand), sizeof(NativeVoiceState), sizeof(NativeSpatialParams),
            sizeof(NativeListenerParams), sizeof(NativeAcousticState), sizeof(NativeModalTrigger),
            sizeof(NativeContinuousSynthParams), sizeof(NativeBusParams), sizeof(NativeSendParams), sizeof(NativeDspParams),
            sizeof(NativeParamValue), sizeof(NativeSnapshotTransition), sizeof(NativeMusicClockDesc), sizeof(NativeMusicMarker),
            sizeof(NativeMusicTrackDesc), sizeof(NativeMusicTransition), sizeof(NativeMusicPosition), sizeof(NativeEvent),
            sizeof(NativeMeterFrame), sizeof(NativeVoiceEnvelope), sizeof(NativeTelemetrySnapshot),
            // ABI 1.1
            sizeof(NativeSoundfieldConfig), sizeof(NativeHrtfTableDesc), sizeof(NativeHdrConfig), sizeof(NativeEventRules),
            sizeof(NativeInstanceDesc), sizeof(NativeAdmission), sizeof(NativeModRoute), sizeof(NativeRtpcDesc),
            sizeof(NativeModulatorDesc), sizeof(NativeStreamingConfig), sizeof(NativeEncodedClipDesc), sizeof(NativePortalDesc),
            sizeof(NativePathInfo), sizeof(NativeEngineStats), sizeof(NativeVoiceRecord),
        };

        private KlangError _probe = KlangError.Uninitialized;

        internal override bool IsSilent => false;

        internal override KlangError Probe()
        {
            if (_probe != KlangError.Uninitialized) return _probe;
#if UNITY_WEBGL && !UNITY_EDITOR
            return _probe = KlangError.PlatformNotSupported;
#else
            try
            {
                _probe = AbiMatches() ? KlangError.None : KlangError.AbiVersionMismatch;
                // Engines that an earlier domain could not destroy would hold slots until the process ends.
                if (_probe == KlangError.None) KlangNative.klang_shutdown();
            }
            catch (DllNotFoundException) { _probe = KlangError.NativeLibraryMissing; }
            // The plug-in is there, but was built without klang-ffi inside.
            catch (EntryPointNotFoundException) { _probe = KlangError.NativeLibraryMissing; }
            catch (BadImageFormatException) { _probe = KlangError.PlatformNotSupported; }
            return _probe;
#endif
        }

        private static bool AbiMatches()
        {
            uint version = KlangNative.klang_abi_version();
            // The major version must match. A newer minor version only adds things.
            if (version >> 16 != KlangAbi.KLANG_ABI_VERSION >> 16 || version < KlangAbi.KLANG_ABI_VERSION) return false;
            for (int i = 0; i < StructSizes.Length; i++)
            {
                if (KlangNative.klang_struct_size((uint)i) != StructSizes[i]) return false;
            }

            // The first voice audit may be hundreds of frames into playback.
            // Resolve its P/Invoke stub during startup, including on CoreCLR.
            NativeVoiceState idle;
            return KlangNative.klang_voice_get_state(0, 0, &idle) == KlangAbi.KLANG_STATUS_INVALID_ENGINE;
        }

        /// <summary>Destroys what is left, before the domain that knows the handles goes away.</summary>
        internal void Shutdown()
        {
            if (_probe == KlangError.None) KlangNative.klang_shutdown();
        }

        internal override ulong BindOutput(ulong engine)
        {
            try { return KlangNative.klang_unity_plugin_bind_engine(engine); }
            catch (EntryPointNotFoundException) { return 0UL; }
        }

        internal override int UnbindOutput(ulong token) => KlangNative.klang_unity_plugin_unbind_callback(token);

        internal override int ConfigDefault(NativeEngineConfig* config) => KlangNative.klang_engine_config_default(config);
        internal override int Create(NativeEngineConfig* config, out ulong engine)
        {
            engine = 0;
            if (config->tier != KlangAbi.KLANG_TIER_FULL && (KlangNative.klang_capabilities() & KlangAbi.KLANG_CAP_TIERS) == 0)
                return KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED;
            return KlangNative.klang_engine_create(config, out engine);
        }
        internal override int Destroy(ulong engine) => KlangNative.klang_engine_destroy(engine);
        internal override int Info(ulong engine, NativeEngineInfo* info) => KlangNative.klang_engine_get_info(engine, info);
        internal override int Render(ulong engine, float* output, uint frames, uint channels) => KlangNative.klang_engine_render_interleaved_f32(engine, output, frames, channels);
        internal override int Update(ulong engine) => KlangNative.klang_engine_update(engine);
        internal override int SampleClock(ulong engine, out ulong sample) => KlangNative.klang_engine_get_sample_clock(engine, out sample);
        internal override int SetOutputRate(ulong engine, uint rate) => KlangNative.klang_engine_set_output_rate(engine, rate);
        internal override int SetTier(ulong engine, uint tier) => KlangNative.klang_engine_set_tier(engine, tier);
        internal override int StopAll(ulong engine, float fadeMs) => KlangNative.klang_engine_stop_all(engine, fadeMs);

        internal override int ClipCreate(ulong engine, NativeClipDesc* desc, void* pcm, out ulong clip) => KlangNative.klang_clip_create(engine, desc, pcm, out clip);
        internal override int PatchCreate(ulong engine, NativeSynthPatchDesc* desc, out ulong patch) => KlangNative.klang_synth_patch_create(engine, desc, out patch);
        internal override int PatchDestroy(ulong engine, ulong patch) => KlangNative.klang_synth_patch_destroy(engine, patch);
        internal override int StreamCreate(ulong engine, NativePcmStreamDesc* desc, out ulong stream) => KlangNative.klang_pcm_stream_create(engine, desc, out stream);
        internal override int StreamWrite(ulong engine, ulong stream, float* pcm, uint frames, out uint written) => KlangNative.klang_pcm_stream_write_f32(engine, stream, pcm, frames, out written);
        internal override int StreamDestroy(ulong engine, ulong stream) => KlangNative.klang_pcm_stream_destroy(engine, stream);

        internal override int VoiceDefault(NativeVoiceCommand* command) => KlangNative.klang_voice_command_default(command);
        internal override int SpatialDefault(NativeSpatialParams* spatial) => KlangNative.klang_spatial_params_default(spatial);
        internal override int Play(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, out ulong voice) => KlangNative.klang_voice_play(engine, command, spatial, out voice);
        internal override int PlayModal(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeModalTrigger* trigger, out ulong voice) => KlangNative.klang_voice_play_modal(engine, command, spatial, trigger, out voice);
        internal override int PlayContinuous(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeContinuousSynthParams* synth, out ulong voice) => KlangNative.klang_voice_play_continuous(engine, command, spatial, synth, out voice);
        internal override int SetContinuous(ulong engine, ulong voice, NativeContinuousSynthParams* synth) => KlangNative.klang_voice_set_continuous(engine, voice, synth);
        internal override int SetSpatial(ulong engine, ulong* voices, NativeSpatialParams* spatial, uint count) => KlangNative.klang_voice_set_spatial(engine, voices, spatial, count);
        internal override int Submit(ulong engine, NativeVoiceCommand* commands, uint count, out uint accepted) => KlangNative.klang_voice_submit(engine, commands, count, out accepted);
        internal override int VoiceState(ulong engine, ulong voice, NativeVoiceState* state) => KlangNative.klang_voice_get_state(engine, voice, state);

        internal override int SetListener(ulong engine, NativeListenerParams* listener) => KlangNative.klang_engine_set_listener(engine, listener);
        internal override int SetAcoustics(ulong engine, ulong voice, NativeAcousticState* state) => KlangNative.klang_engine_set_acoustic_state(engine, voice, state);
        internal override int SetRolloff(ulong engine, uint curve, float* gains, uint count) => KlangNative.klang_engine_set_rolloff_curve(engine, curve, gains, count);

        internal override int BusParent(ulong engine, uint bus, uint parent) => KlangNative.klang_bus_set_parent(engine, bus, parent);
        internal override int BusParams(ulong engine, uint bus, NativeBusParams* values) => KlangNative.klang_bus_set_params(engine, bus, values);
        internal override int BusSend(ulong engine, uint source, uint destination, NativeSendParams* values) => KlangNative.klang_bus_set_send(engine, source, destination, values);
        internal override int DspDefault(uint kind, NativeDspParams* values) => KlangNative.klang_dsp_params_default(kind, values);
        internal override int BusDsp(ulong engine, uint bus, uint slot, NativeDspParams* values) => KlangNative.klang_bus_set_dsp(engine, bus, slot, values);
        internal override int SnapshotDefine(ulong engine, uint snapshot, NativeParamValue* values, uint count) => KlangNative.klang_snapshot_define(engine, snapshot, values, count);
        internal override int SnapshotApply(ulong engine, uint snapshot, NativeSnapshotTransition* transition) => KlangNative.klang_snapshot_apply(engine, snapshot, transition);

        internal override int TrackCreate(ulong engine, NativeMusicTrackDesc* desc, NativeMusicMarker* markers, out ulong track) => KlangNative.klang_music_track_create(engine, desc, markers, out track);
        internal override int TrackDestroy(ulong engine, ulong track) => KlangNative.klang_music_track_destroy(engine, track);
        internal override int Transition(ulong engine, NativeMusicTransition* transition) => KlangNative.klang_music_transition(engine, transition);
        internal override int StemGain(ulong engine, ulong track, uint stem, float gain, float rampMs, uint quantize) => KlangNative.klang_music_set_stem_gain(engine, track, stem, gain, rampMs, quantize);
        internal override int MusicPosition(ulong engine, NativeMusicPosition* position) => KlangNative.klang_music_get_position(engine, position);

        internal override int Telemetry(ulong engine, NativeTelemetrySnapshot* snapshot) => KlangNative.klang_engine_get_telemetry(engine, snapshot);
        internal override int PollEvents(ulong engine, NativeEvent* events, uint capacity, out uint count) => KlangNative.klang_engine_poll_events(engine, events, capacity, out count);
        internal override int ReadMeters(ulong engine, NativeMeterFrame* frames, uint capacity, out uint count) => KlangNative.klang_engine_read_meters(engine, frames, capacity, out count);
        internal override int ReadEnvelopes(ulong engine, NativeVoiceEnvelope* envelopes, uint capacity, out uint count) => KlangNative.klang_engine_read_voice_envelopes(engine, envelopes, capacity, out count);
    }
}
