#nullable enable
using System.Runtime.InteropServices;
using System.Security;

namespace Klang.Native
{
    /// <summary>
    /// The C ABI of klang.h in header order: the base API and tier extension here, with v1.1 in KlangNative.V11.cs. Read every status with <see cref="KlangResult.FromNative"/>.
    /// Engine handles are generational, 0 is none. Nothing here takes a delegate: managed code on the mixer thread would
    /// attach that thread to the scripting runtime, and garbage collections would interrupt all sound again.
    /// </summary>
    [SuppressUnmanagedCodeSecurity]
    internal static unsafe partial class KlangNative
    {
#if (UNITY_IOS || UNITY_TVOS || UNITY_VISIONOS) && !UNITY_EDITOR
        internal const string Lib = "__Internal";
#else
        // One library: klang-ffi is linked into the Unity plug-in, whose file name must start with "audioplugin".
        internal const string Lib = "audioplugin_klang";
#endif

        // ---- Library

        [DllImport(Lib)] internal static extern uint klang_abi_version();
        [DllImport(Lib)] internal static extern ulong klang_capabilities();
        [DllImport(Lib)] internal static extern byte* klang_status_message(int status);
        [DllImport(Lib)] internal static extern uint klang_struct_size(uint index);
        /// <summary>Destroys every engine in the process.</summary>
        [DllImport(Lib)] internal static extern void klang_shutdown();

        // ---- Engine

        [DllImport(Lib)] internal static extern int klang_engine_config_default(NativeEngineConfig* outConfig);
        [DllImport(Lib)] internal static extern int klang_engine_create(NativeEngineConfig* config, out ulong outEngine);
        [DllImport(Lib)] internal static extern int klang_engine_destroy(ulong engine);
        [DllImport(Lib)] internal static extern int klang_engine_get_info(ulong engine, NativeEngineInfo* outInfo);
        /// <summary>Audio thread. Fills the buffer with silence on every error, a stale handle included.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_render_interleaved_f32(ulong engine, float* output, uint frames, uint channels);
        /// <summary>Once per frame, before events, meters and envelopes are read.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_update(ulong engine);
        [DllImport(Lib)] internal static extern int klang_engine_get_sample_clock(ulong engine, out ulong outSample);
        [DllImport(Lib)] internal static extern int klang_engine_set_output_rate(ulong engine, uint sampleRate);
        [DllImport(Lib)] internal static extern int klang_engine_set_tier(ulong engine, uint tier);
        [DllImport(Lib)] internal static extern int klang_engine_stop_all(ulong engine, float fadeMs);

        // ---- Assets and streams

        [DllImport(Lib)] internal static extern int klang_clip_create(ulong engine, NativeClipDesc* desc, void* pcm, out ulong outClip);
        [DllImport(Lib)] internal static extern int klang_clip_destroy(ulong engine, ulong clip);
        [DllImport(Lib)] internal static extern int klang_synth_patch_create(ulong engine, NativeSynthPatchDesc* desc, out ulong outPatch);
        [DllImport(Lib)] internal static extern int klang_synth_patch_destroy(ulong engine, ulong patch);
        [DllImport(Lib)] internal static extern int klang_pcm_stream_create(ulong engine, NativePcmStreamDesc* desc, out ulong outStream);
        /// <summary>Wait-free, one producer thread per stream.</summary>
        [DllImport(Lib)] internal static extern int klang_pcm_stream_write_f32(ulong engine, ulong stream, float* pcm, uint frames, out uint outWritten);
        [DllImport(Lib)] internal static extern int klang_pcm_stream_end(ulong engine, ulong stream);
        [DllImport(Lib)] internal static extern int klang_pcm_stream_destroy(ulong engine, ulong stream);

        // ---- Voices

        [DllImport(Lib)] internal static extern int klang_voice_command_default(NativeVoiceCommand* outCommand);
        [DllImport(Lib)] internal static extern int klang_spatial_params_default(NativeSpatialParams* outParams);
        [DllImport(Lib)] internal static extern int klang_voice_play(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, out ulong outVoice);
        [DllImport(Lib)] internal static extern int klang_voice_play_modal(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeModalTrigger* trigger, out ulong outVoice);
        [DllImport(Lib)] internal static extern int klang_voice_play_continuous(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeContinuousSynthParams* @params, out ulong outVoice);
        [DllImport(Lib)] internal static extern int klang_voice_strike_modal(ulong engine, ulong voice, NativeModalTrigger* trigger);
        [DllImport(Lib)] internal static extern int klang_voice_set_continuous(ulong engine, ulong voice, NativeContinuousSynthParams* @params);
        /// <summary>One call per frame for all moving voices. Stale ids are skipped.</summary>
        [DllImport(Lib)] internal static extern int klang_voice_set_spatial(ulong engine, ulong* voices, NativeSpatialParams* @params, uint count);
        /// <summary>PLAY commands get their new voice id written back. Stops at the first refusal.</summary>
        [DllImport(Lib)] internal static extern int klang_voice_submit(ulong engine, NativeVoiceCommand* commands, uint count, out uint outAccepted);
        [DllImport(Lib)] internal static extern int klang_voice_get_state(ulong engine, ulong voice, NativeVoiceState* outState);

        // ---- Listener and acoustics

        [DllImport(Lib)] internal static extern int klang_engine_set_listener(ulong engine, NativeListenerParams* listener);
        [DllImport(Lib)] internal static extern int klang_engine_set_acoustic_state(ulong engine, ulong voice, NativeAcousticState* state);
        [DllImport(Lib)] internal static extern int klang_engine_set_rolloff_curve(ulong engine, uint curve, float* gains, uint count);

        // ---- Mixer

        [DllImport(Lib)] internal static extern int klang_bus_set_parent(ulong engine, uint bus, uint parent);
        [DllImport(Lib)] internal static extern int klang_bus_set_params(ulong engine, uint bus, NativeBusParams* @params);
        [DllImport(Lib)] internal static extern int klang_bus_set_send(ulong engine, uint source, uint destination, NativeSendParams* @params);
        [DllImport(Lib)] internal static extern int klang_dsp_params_default(uint kind, NativeDspParams* outParams);
        [DllImport(Lib)] internal static extern int klang_bus_set_dsp(ulong engine, uint bus, uint slot, NativeDspParams* @params);
        [DllImport(Lib)] internal static extern int klang_engine_set_params(ulong engine, NativeParamValue* values, uint count, float rampMs);
        [DllImport(Lib)] internal static extern int klang_snapshot_define(ulong engine, uint snapshot, NativeParamValue* values, uint count);
        [DllImport(Lib)] internal static extern int klang_snapshot_apply(ulong engine, uint snapshot, NativeSnapshotTransition* transition);

        // ---- Music

        [DllImport(Lib)] internal static extern int klang_music_set_clock(ulong engine, NativeMusicClockDesc* desc);
        [DllImport(Lib)] internal static extern int klang_music_track_create(ulong engine, NativeMusicTrackDesc* desc, NativeMusicMarker* markers, out ulong outTrack);
        [DllImport(Lib)] internal static extern int klang_music_track_destroy(ulong engine, ulong track);
        [DllImport(Lib)] internal static extern int klang_music_transition(ulong engine, NativeMusicTransition* transition);
        [DllImport(Lib)] internal static extern int klang_music_set_stem_gain(ulong engine, ulong track, uint stem, float gain, float rampMs, uint quantize);
        [DllImport(Lib)] internal static extern int klang_music_get_position(ulong engine, NativeMusicPosition* outPosition);

        // ---- Telemetry, filled by klang_engine_update

        [DllImport(Lib)] internal static extern int klang_engine_get_telemetry(ulong engine, NativeTelemetrySnapshot* outSnapshot);
        [DllImport(Lib)] internal static extern int klang_engine_poll_events(ulong engine, NativeEvent* outEvents, uint capacity, out uint outCount);
        [DllImport(Lib)] internal static extern int klang_engine_read_meters(ulong engine, NativeMeterFrame* outFrames, uint capacity, out uint outCount);
        [DllImport(Lib)] internal static extern int klang_engine_read_voice_envelopes(ulong engine, NativeVoiceEnvelope* outEnvelopes, uint capacity, out uint outCount);

        // ---- Unity mixer effect (crate klang-unity-plugin, not part of klang.h)

        /// <summary>Lets the "Klang Master Output" effect render this engine. Returns a token, or 0 when nothing was bound.</summary>
        [DllImport(Lib)] internal static extern ulong klang_unity_plugin_bind_engine(ulong engine);
        /// <summary>Negative: a render call is still running, so keep the engine alive and call again. Takes the token of the bind.</summary>
        [DllImport(Lib)] internal static extern int klang_unity_plugin_unbind_callback(ulong token);
        /// <summary>Longest time between two mixer callbacks in microseconds, since the last call or bind. A steady mixer gives one buffer period.</summary>
        [DllImport(Lib)] internal static extern float klang_unity_plugin_take_longest_gap_us();
    }
}
