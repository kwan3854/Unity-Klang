#nullable enable
using Klang.Native;

namespace Klang
{
    /// <summary>
    /// Where the optional native features join the engine. Each has its own file, KlangEngine.{Soundfield, Hdr, Modulation, Media,
    /// Portals, Live}.cs, and implements the hooks it needs there. The compiler drops the call of a hook without a body.
    /// All hooks run on the main thread while an engine exists; those that run every frame must not allocate.
    /// </summary>
    public sealed unsafe partial class KlangEngine
    {
        private ulong _capabilities;

        /// <summary>Last accepted budget, also used when the audio device restarts.</summary>
        public KlangCapabilityTier Tier { get; private set; }

        /// <summary>Queues a native budget change without restarting sounds or the output device.</summary>
        public KlangResult SetTier(KlangCapabilityTier tier)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if ((uint)tier > KlangAbi.KLANG_TIER_ULTRA_COMPACT) return KlangError.InvalidArgument;
            if (!Has(KlangAbi.KLANG_CAP_TIERS)) return KlangError.NotImplemented;
            int status = _api.SetTier(_engine, (uint)tier);
            if (status == KlangAbi.KLANG_STATUS_OK) Tier = tier;
            return KlangResult.FromNative(status);
        }

        /// <summary>
        /// Whether the library makes good on a KLANG_CAP_* bit. Without the bit its functions return NOT_IMPLEMENTED, and the
        /// engine has to do what v0.1 did.
        /// </summary>
        internal bool Has(uint capability) => (_capabilities & capability) == capability;

        /// <summary>For a call whose feature this library does not have.</summary>
        private KlangResult Missing => _engine == 0UL ? KlangError.EngineNotRunning : KlangError.NotImplemented;

        /// <summary>A new native engine, before it gets clips, events or a mixer.</summary>
        private void StartFeatures()
        {
            StartSoundfield();
            StartHdr();
            StartModulation();
            StartMedia();
            StartPortals();
            StartLive();
        }

        /// <summary>Once per frame, before the changes of this frame are sent.</summary>
        private void UpdateFeatures()
        {
            UpdateMedia();
            UpdateModulation();
            UpdateHdr();
            UpdatePortals();
            UpdateSoundfield();
        }

        /// <summary>The native engine is about to go, with every id it gave out.</summary>
        private void StopFeatures()
        {
            StopLive();
            StopPortals();
            StopMedia();
            StopModulation();
            StopHdr();
            StopSoundfield();
        }

        partial void StartSoundfield();
        partial void UpdateSoundfield();
        partial void StopSoundfield();

        partial void StartHdr();
        partial void UpdateHdr();
        partial void StopHdr();

        partial void StartModulation();
        /// <summary>Curves, parameters and modulators. Runs before the events that refer to them.</summary>
        partial void UploadModulation();
        /// <summary>Limits and routes of one event, after loading and after every live edit.</summary>
        partial void DefineEvent(KlangEventData data);
        partial void UpdateModulation();
        partial void StopModulation();
        partial void OnInstanceEnded(in NativeEvent e);

        partial void StartMedia();
        partial void UpdateMedia();
        partial void StopMedia();
        partial void OnClipReady(in NativeEvent e);
        partial void OnClipReleased(in NativeEvent e);
        partial void OnStreamUnderrun(in NativeEvent e);

        partial void StartPortals();
        partial void UpdatePortals();
        partial void StopPortals();
        /// <summary>A slot of _instances was taken; whatever is remembered about the one before no longer holds.</summary>
        partial void OnInstanceAllocated(int index);
        /// <summary>A slot of _voices got its native voice.</summary>
        partial void OnVoiceStarted(int slot);

        partial void StartLive();
        /// <summary>At the end of a frame, when the telemetry of this frame has arrived.</summary>
        partial void UpdateLive();
        partial void StopLive();
    }
}
