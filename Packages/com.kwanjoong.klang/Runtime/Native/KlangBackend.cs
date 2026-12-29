#nullable enable

namespace Klang.Native
{
    /// <summary>
    /// What <see cref="KlangEngine"/> needs from the ABI. Two implementations: the native library, and a silent one that
    /// keeps handles and time working on a machine where the library was never built. Statuses are raw KlangStatus values.
    /// </summary>
    internal abstract unsafe partial class KlangBackend
    {
        internal abstract bool IsSilent { get; }
        /// <summary><see cref="KlangError.None"/> when engines can be created.</summary>
        internal abstract KlangError Probe();

        internal abstract int ConfigDefault(NativeEngineConfig* config);
        internal abstract int Create(NativeEngineConfig* config, out ulong engine);
        internal abstract int Destroy(ulong engine);
        internal abstract int Info(ulong engine, NativeEngineInfo* info);
        internal abstract int Render(ulong engine, float* output, uint frames, uint channels);
        internal abstract int Update(ulong engine);
        internal abstract int SampleClock(ulong engine, out ulong sample);
        internal virtual int SetOutputRate(ulong engine, uint rate) => KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED;
        internal abstract int SetTier(ulong engine, uint tier);
        internal abstract int StopAll(ulong engine, float fadeMs);

        internal abstract int ClipCreate(ulong engine, NativeClipDesc* desc, void* pcm, out ulong clip);
        internal abstract int PatchCreate(ulong engine, NativeSynthPatchDesc* desc, out ulong patch);
        internal abstract int PatchDestroy(ulong engine, ulong patch);
        internal abstract int StreamCreate(ulong engine, NativePcmStreamDesc* desc, out ulong stream);
        internal abstract int StreamWrite(ulong engine, ulong stream, float* pcm, uint frames, out uint written);
        internal abstract int StreamDestroy(ulong engine, ulong stream);

        internal abstract int VoiceDefault(NativeVoiceCommand* command);
        internal abstract int SpatialDefault(NativeSpatialParams* spatial);
        internal abstract int Play(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, out ulong voice);
        internal abstract int PlayModal(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeModalTrigger* trigger, out ulong voice);
        internal abstract int PlayContinuous(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeContinuousSynthParams* synth, out ulong voice);
        internal abstract int SetContinuous(ulong engine, ulong voice, NativeContinuousSynthParams* synth);
        internal abstract int SetSpatial(ulong engine, ulong* voices, NativeSpatialParams* spatial, uint count);
        internal abstract int Submit(ulong engine, NativeVoiceCommand* commands, uint count, out uint accepted);
        internal abstract int VoiceState(ulong engine, ulong voice, NativeVoiceState* state);

        internal abstract int SetListener(ulong engine, NativeListenerParams* listener);
        internal abstract int SetAcoustics(ulong engine, ulong voice, NativeAcousticState* state);
        internal abstract int SetRolloff(ulong engine, uint curve, float* gains, uint count);

        internal abstract int BusParent(ulong engine, uint bus, uint parent);
        internal abstract int BusParams(ulong engine, uint bus, NativeBusParams* values);
        internal abstract int BusSend(ulong engine, uint source, uint destination, NativeSendParams* values);
        internal abstract int DspDefault(uint kind, NativeDspParams* values);
        internal abstract int BusDsp(ulong engine, uint bus, uint slot, NativeDspParams* values);
        internal abstract int SnapshotDefine(ulong engine, uint snapshot, NativeParamValue* values, uint count);
        internal abstract int SnapshotApply(ulong engine, uint snapshot, NativeSnapshotTransition* transition);

        internal abstract int TrackCreate(ulong engine, NativeMusicTrackDesc* desc, NativeMusicMarker* markers, out ulong track);
        internal abstract int TrackDestroy(ulong engine, ulong track);
        internal abstract int Transition(ulong engine, NativeMusicTransition* transition);
        internal abstract int StemGain(ulong engine, ulong track, uint stem, float gain, float rampMs, uint quantize);
        internal abstract int MusicPosition(ulong engine, NativeMusicPosition* position);

        internal abstract int Telemetry(ulong engine, NativeTelemetrySnapshot* snapshot);
        internal abstract int PollEvents(ulong engine, NativeEvent* events, uint capacity, out uint count);
        internal abstract int ReadMeters(ulong engine, NativeMeterFrame* frames, uint capacity, out uint count);
        internal abstract int ReadEnvelopes(ulong engine, NativeVoiceEnvelope* envelopes, uint capacity, out uint count);

        /// <summary>Connects the engine to the mixer effect. 0 when this library has no such effect.</summary>
        internal abstract ulong BindOutput(ulong engine);
        /// <summary>Negative while a render call is still running.</summary>
        internal abstract int UnbindOutput(ulong token);
    }
}
