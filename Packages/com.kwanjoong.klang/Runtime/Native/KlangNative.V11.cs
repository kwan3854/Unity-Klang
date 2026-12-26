#nullable enable
using System.Runtime.InteropServices;

namespace Klang.Native
{
    internal static unsafe partial class KlangNative
    {
        // ---- Soundfield

        [DllImport(Lib)] internal static extern int klang_soundfield_config_default(NativeSoundfieldConfig* outConfig);
        [DllImport(Lib)] internal static extern int klang_engine_set_soundfield(ulong engine, NativeSoundfieldConfig* config);
        /// <summary>A null desc returns to the built-in head. count = ears * channels * taps.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_set_hrtf_table(ulong engine, NativeHrtfTableDesc* desc, float* coefficients, uint count);

        // ---- Admission and HDR

        [DllImport(Lib)] internal static extern int klang_hdr_config_default(NativeHdrConfig* outConfig);
        [DllImport(Lib)] internal static extern int klang_engine_set_hdr(ulong engine, NativeHdrConfig* config);
        [DllImport(Lib)] internal static extern int klang_event_rules_default(NativeEventRules* outRules);
        [DllImport(Lib)] internal static extern int klang_event_define(ulong engine, uint @event, NativeEventRules* rules, NativeModRoute* routes, uint routeCount);
        [DllImport(Lib)] internal static extern int klang_polyphony_group_define(ulong engine, uint group, uint maxInstances, uint stealPolicy);
        /// <summary>A refusal is not an error: OK, instance 0 and the reason in the admission. spatial may be null.</summary>
        [DllImport(Lib)] internal static extern int klang_instance_begin(ulong engine, NativeInstanceDesc* desc, NativeSpatialParams* spatial, out ulong outInstance, NativeAdmission* outAdmission);
        [DllImport(Lib)] internal static extern int klang_instance_stop(ulong engine, ulong instance, float fadeMs);

        // ---- Modulation

        [DllImport(Lib)] internal static extern int klang_instance_set_rtpcs(ulong engine, ulong instance, NativeParamValue* values, uint count);
        [DllImport(Lib)] internal static extern int klang_curve_define(ulong engine, uint curve, float* points, uint count);
        [DllImport(Lib)] internal static extern int klang_rtpc_define(ulong engine, uint rtpc, NativeRtpcDesc* desc);
        [DllImport(Lib)] internal static extern int klang_modulator_desc_default(uint kind, NativeModulatorDesc* outDesc);
        [DllImport(Lib)] internal static extern int klang_modulator_define(ulong engine, uint modulator, NativeModulatorDesc* desc);

        // ---- Encoded clips and streaming

        [DllImport(Lib)] internal static extern int klang_streaming_config_default(NativeStreamingConfig* outConfig);
        [DllImport(Lib)] internal static extern int klang_engine_set_streaming(ulong engine, NativeStreamingConfig* config);
        [DllImport(Lib)] internal static extern int klang_clip_create_encoded(ulong engine, NativeEncodedClipDesc* desc, void* data, ulong bytes, out ulong outClip);
        /// <summary>The path is UTF-8 and ends with 0; 0 bytes means to the end of the file. The worker opens it: see KLANG_EVENT_CLIP_READY.</summary>
        [DllImport(Lib)] internal static extern int klang_clip_create_file(ulong engine, NativeEncodedClipDesc* desc, byte* path, ulong offset, ulong bytes, out ulong outClip);

        // ---- Rooms and portals

        [DllImport(Lib)] internal static extern int klang_portal_update(ulong engine, NativePortalDesc* portals, uint count);
        [DllImport(Lib)] internal static extern int klang_portal_set_openness(ulong engine, uint* portals, float* openness, uint count);
        [DllImport(Lib)] internal static extern int klang_voice_set_room(ulong engine, ulong* voices, uint* rooms, uint count);
        [DllImport(Lib)] internal static extern int klang_listener_set_room(ulong engine, uint room);
        [DllImport(Lib)] internal static extern int klang_voice_get_paths(ulong engine, ulong voice, NativePathInfo* outPaths, uint capacity, out uint outCount);

        // ---- Live telemetry

        [DllImport(Lib)] internal static extern int klang_engine_set_live_telemetry(ulong engine, uint flags);
        [DllImport(Lib)] internal static extern int klang_engine_get_stats(ulong engine, NativeEngineStats* outStats);
        /// <summary>Loudest first.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_read_voices(ulong engine, NativeVoiceRecord* outRecords, uint capacity, out uint outCount);
    }
}
