#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// Playback. Main thread only. Calls queue commands for the audio thread; they never allocate or throw, and a full
    /// queue returns <see cref="KlangError.CommandQueueFull"/>. Parameter curves are evaluated here, not in native code.
    /// </summary>
    public interface IKlangEngine
    {
        KlangEngineState State { get; }
        KlangResult<KlangHandle> Play(in KlangPlayRequest request);
        /// <summary>Omit the duration for the longest authored envelope release (at least 20 ms).</summary>
        KlangResult Stop(KlangHandle handle, float fadeSeconds = -1f);
        KlangResult SetPaused(KlangHandle handle, bool paused);
        KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity);
        KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction);
        KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value);
        KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value);
        KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value);
        KlangResult SetListener(in KlangListenerPose pose);
        KlangResult SetRoom(in KlangAcousticProbeSnapshot room);
        bool IsPlaying(KlangHandle handle);
    }

    /// <summary>Material-pair Foley: matrix lookup, sample layers and modal or stick-slip synthesis in one call.</summary>
    public interface IKlangFoley
    {
        KlangResult<KlangHandle> Strike(in KlangImpact impact);
        KlangResult<KlangHandle> BeginScrape(in KlangImpact contact);
        KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce);
    }

    public interface IKlangMixer
    {
        KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f);
        KlangResult SetBusMute(KlangBusKind bus, bool muted);
        /// <summary>Omit the duration to use the asset's fade in or fade out.</summary>
        KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = -1f);
        bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter);
    }

    public interface IKlangMusic
    {
        KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate);
        KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar);
        KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f);
        KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat);
        KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate);
        bool TryReadPosition(out KlangMusicPosition position);
    }

    /// <summary>
    /// Voice-chat streams: ordered mono PCM at 16, 24 or 48 kHz. <c>Write</c> may run on one thread per stream and returns
    /// how many frames fitted; the rest is dropped by the caller. Jitter buffering, codec and echo cancellation are upstream.
    /// </summary>
    public interface IKlangVoiceChat
    {
        KlangResult<KlangHandle> OpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx = KlangVoiceFx.Clean);
        KlangResult<int> Write(KlangHandle stream, ReadOnlySpan<float> mono);
        bool TryReadLevel(KlangHandle stream, out KlangVoiceLevel level);
        KlangResult CloseStream(KlangHandle stream);
    }

    public interface IKlangTelemetry
    {
        bool TryReadStats(out KlangEngineStats stats);
        /// <summary>Fills the span with the most audible voices first and returns how many it wrote.</summary>
        int CopyVoices(Span<KlangVoiceInfo> destination);
    }
}
