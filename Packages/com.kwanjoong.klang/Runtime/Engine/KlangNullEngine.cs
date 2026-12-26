#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    /// <summary>What callers get while no engine runs, so nobody has to check for null.</summary>
    internal sealed class KlangNullEngine : IKlangEngine, IKlangFoley, IKlangMixer, IKlangHdr, IKlangPortals, IKlangMusic, IKlangVoiceChat, IKlangTelemetry
    {
        internal static readonly KlangNullEngine Instance = new KlangNullEngine();
        private const KlangError Off = KlangError.EngineNotRunning;

        public KlangEngineState State => KlangEngineState.Stopped;
        public KlangResult<KlangHandle> Play(in KlangPlayRequest request) => Off;
        public KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f) => Off;
        public KlangResult SetPaused(KlangHandle handle, bool paused) => Off;
        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity) => Off;
        public KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction) => Off;
        public KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value) => Off;
        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value) => Off;
        public KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value) => Off;
        public KlangResult SetListener(in KlangListenerPose pose) => Off;
        public KlangResult SetRoom(in KlangAcousticProbeSnapshot room) => Off;
        public bool IsPlaying(KlangHandle handle) => false;

        public KlangResult<KlangHandle> Strike(in KlangImpact impact) => Off;
        public KlangResult<KlangHandle> BeginScrape(in KlangImpact contact) => Off;
        public KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce) => Off;

        public KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f) => Off;
        public KlangResult SetBusMute(KlangBusKind bus, bool muted) => Off;
        public KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f) => Off;
        public bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter) { meter = default; return false; }

        public KlangResult SetHdr(in KlangHdrSettings settings) => Off;
        public bool TryReadHdr(out float windowTopDb, out float windowBottomDb) { windowTopDb = windowBottomDb = 0f; return false; }

        public KlangResult SetPortal(in KlangPortalState portal) => Off;
        public KlangResult SetPortalOpenness(int portal, float openness) => Off;
        public KlangResult RemovePortal(int portal) => Off;
        public KlangResult SetRoom(KlangHandle handle, int room) => Off;
        public KlangResult SetListenerRoom(int room) => Off;
        public int CopyPath(KlangHandle handle, int path, Span<Vector3> points) => 0;

        public KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate) => Off;
        public KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar) => Off;
        public KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f) => Off;
        public KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat) => Off;
        public KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate) => Off;
        public bool TryReadPosition(out KlangMusicPosition position) { position = default; return false; }

        public KlangResult<KlangHandle> OpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx = KlangVoiceFx.Clean) => Off;
        public KlangResult<int> Write(KlangHandle stream, ReadOnlySpan<float> mono) => Off;
        public bool TryReadLevel(KlangHandle stream, out KlangVoiceLevel level) { level = default; return false; }
        public KlangResult CloseStream(KlangHandle stream) => Off;

        public bool TryReadStats(out KlangEngineStats stats) { stats = default; return false; }
        public int CopyVoices(Span<KlangVoiceInfo> destination) => 0;
    }
}
