#nullable enable

namespace Klang.Native
{
    // What ABI 1.1 adds. A function whose KLANG_CAP_* bit is clear returns KLANG_STATUS_NOT_IMPLEMENTED: ask KlangEngine.Has first.
    internal abstract unsafe partial class KlangBackend
    {
        // Functions of v1.0 that nothing needed before v0.2.
        internal abstract int ClipDestroy(ulong engine, ulong clip);
        internal abstract int SetParams(ulong engine, NativeParamValue* values, uint count, float rampMs);

        internal abstract int SoundfieldDefault(NativeSoundfieldConfig* config);
        internal abstract int SetSoundfield(ulong engine, NativeSoundfieldConfig* config);
        internal abstract int SetHrtfTable(ulong engine, NativeHrtfTableDesc* desc, float* coefficients, uint count);

        internal abstract int HdrDefault(NativeHdrConfig* config);
        internal abstract int SetHdr(ulong engine, NativeHdrConfig* config);
        internal abstract int RulesDefault(NativeEventRules* rules);
        internal abstract int EventDefine(ulong engine, uint id, NativeEventRules* rules, NativeModRoute* routes, uint routeCount);
        internal abstract int GroupDefine(ulong engine, uint group, uint maxInstances, uint stealPolicy);
        internal abstract int InstanceBegin(ulong engine, NativeInstanceDesc* desc, NativeSpatialParams* spatial, out ulong instance, NativeAdmission* admission);
        internal abstract int InstanceStop(ulong engine, ulong instance, float fadeMs);
        internal abstract int InstanceRtpcs(ulong engine, ulong instance, NativeParamValue* values, uint count);
        internal abstract int CurveDefine(ulong engine, uint curve, float* points, uint count);
        internal abstract int RtpcDefine(ulong engine, uint rtpc, NativeRtpcDesc* desc);
        internal abstract int ModulatorDefault(uint kind, NativeModulatorDesc* desc);
        internal abstract int ModulatorDefine(ulong engine, uint modulator, NativeModulatorDesc* desc);

        internal abstract int StreamingDefault(NativeStreamingConfig* config);
        internal abstract int SetStreaming(ulong engine, NativeStreamingConfig* config);
        internal abstract int ClipCreateEncoded(ulong engine, NativeEncodedClipDesc* desc, void* data, ulong bytes, out ulong clip);
        internal abstract int ClipCreateFile(ulong engine, NativeEncodedClipDesc* desc, byte* path, ulong offset, ulong bytes, out ulong clip);

        internal abstract int PortalUpdate(ulong engine, NativePortalDesc* portals, uint count);
        internal abstract int PortalOpenness(ulong engine, uint* portals, float* openness, uint count);
        internal abstract int VoiceRooms(ulong engine, ulong* voices, uint* rooms, uint count);
        internal abstract int ListenerRoom(ulong engine, uint room);
        internal abstract int VoicePaths(ulong engine, ulong voice, NativePathInfo* paths, uint capacity, out uint count);

        internal abstract int SetLiveTelemetry(ulong engine, uint flags);
        internal abstract int Stats(ulong engine, NativeEngineStats* stats);
        internal abstract int ReadVoices(ulong engine, NativeVoiceRecord* records, uint capacity, out uint count);
    }
}
