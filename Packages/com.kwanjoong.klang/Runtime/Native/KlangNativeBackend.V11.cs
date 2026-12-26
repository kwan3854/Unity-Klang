#nullable enable

namespace Klang.Native
{
    internal sealed unsafe partial class KlangNativeBackend
    {
        internal override int ClipDestroy(ulong engine, ulong clip) => KlangNative.klang_clip_destroy(engine, clip);
        internal override int SetParams(ulong engine, NativeParamValue* values, uint count, float rampMs) => KlangNative.klang_engine_set_params(engine, values, count, rampMs);

        internal override int SoundfieldDefault(NativeSoundfieldConfig* config) => KlangNative.klang_soundfield_config_default(config);
        internal override int SetSoundfield(ulong engine, NativeSoundfieldConfig* config) => KlangNative.klang_engine_set_soundfield(engine, config);
        internal override int SetHrtfTable(ulong engine, NativeHrtfTableDesc* desc, float* coefficients, uint count) => KlangNative.klang_engine_set_hrtf_table(engine, desc, coefficients, count);

        internal override int HdrDefault(NativeHdrConfig* config) => KlangNative.klang_hdr_config_default(config);
        internal override int SetHdr(ulong engine, NativeHdrConfig* config) => KlangNative.klang_engine_set_hdr(engine, config);
        internal override int RulesDefault(NativeEventRules* rules) => KlangNative.klang_event_rules_default(rules);
        internal override int EventDefine(ulong engine, uint id, NativeEventRules* rules, NativeModRoute* routes, uint routeCount) => KlangNative.klang_event_define(engine, id, rules, routes, routeCount);
        internal override int GroupDefine(ulong engine, uint group, uint maxInstances, uint stealPolicy) => KlangNative.klang_polyphony_group_define(engine, group, maxInstances, stealPolicy);
        internal override int InstanceBegin(ulong engine, NativeInstanceDesc* desc, NativeSpatialParams* spatial, out ulong instance, NativeAdmission* admission) => KlangNative.klang_instance_begin(engine, desc, spatial, out instance, admission);
        internal override int InstanceStop(ulong engine, ulong instance, float fadeMs) => KlangNative.klang_instance_stop(engine, instance, fadeMs);
        internal override int InstanceRtpcs(ulong engine, ulong instance, NativeParamValue* values, uint count) => KlangNative.klang_instance_set_rtpcs(engine, instance, values, count);
        internal override int CurveDefine(ulong engine, uint curve, float* points, uint count) => KlangNative.klang_curve_define(engine, curve, points, count);
        internal override int RtpcDefine(ulong engine, uint rtpc, NativeRtpcDesc* desc) => KlangNative.klang_rtpc_define(engine, rtpc, desc);
        internal override int ModulatorDefault(uint kind, NativeModulatorDesc* desc) => KlangNative.klang_modulator_desc_default(kind, desc);
        internal override int ModulatorDefine(ulong engine, uint modulator, NativeModulatorDesc* desc) => KlangNative.klang_modulator_define(engine, modulator, desc);

        internal override int StreamingDefault(NativeStreamingConfig* config) => KlangNative.klang_streaming_config_default(config);
        internal override int SetStreaming(ulong engine, NativeStreamingConfig* config) => KlangNative.klang_engine_set_streaming(engine, config);
        internal override int ClipCreateEncoded(ulong engine, NativeEncodedClipDesc* desc, void* data, ulong bytes, out ulong clip) => KlangNative.klang_clip_create_encoded(engine, desc, data, bytes, out clip);
        internal override int ClipCreateFile(ulong engine, NativeEncodedClipDesc* desc, byte* path, ulong offset, ulong bytes, out ulong clip) => KlangNative.klang_clip_create_file(engine, desc, path, offset, bytes, out clip);

        internal override int PortalUpdate(ulong engine, NativePortalDesc* portals, uint count) => KlangNative.klang_portal_update(engine, portals, count);
        internal override int PortalOpenness(ulong engine, uint* portals, float* openness, uint count) => KlangNative.klang_portal_set_openness(engine, portals, openness, count);
        internal override int VoiceRooms(ulong engine, ulong* voices, uint* rooms, uint count) => KlangNative.klang_voice_set_room(engine, voices, rooms, count);
        internal override int ListenerRoom(ulong engine, uint room) => KlangNative.klang_listener_set_room(engine, room);
        internal override int VoicePaths(ulong engine, ulong voice, NativePathInfo* paths, uint capacity, out uint count) => KlangNative.klang_voice_get_paths(engine, voice, paths, capacity, out count);

        internal override int SetLiveTelemetry(ulong engine, uint flags) => KlangNative.klang_engine_set_live_telemetry(engine, flags);
        internal override int Stats(ulong engine, NativeEngineStats* stats) => KlangNative.klang_engine_get_stats(engine, stats);
        internal override int ReadVoices(ulong engine, NativeVoiceRecord* records, uint capacity, out uint count) => KlangNative.klang_engine_read_voices(engine, records, capacity, out count);
    }
}
