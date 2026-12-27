#nullable enable
using System;
using Klang.Native;
using UnityEngine;
using UnityEngine.Audio;

namespace Klang
{
    /// <summary>Native mixing budget. All settings retain the device rate and sample clock.</summary>
    public enum KlangCapabilityTier : uint
    {
        Full = KlangAbi.KLANG_TIER_FULL,
        HandheldLite = KlangAbi.KLANG_TIER_HANDHELD_LITE,
        UltraCompact = KlangAbi.KLANG_TIER_ULTRA_COMPACT,
    }

    public enum KlangOutputMode : byte
    {
        /// <summary>The native mixer effect, or the managed filter where the effect does not exist.</summary>
        Auto = 0,
        /// <summary>Only the native mixer effect. <see cref="KlangEngine.Create"/> fails without it.</summary>
        NativeMixerEffect = 1,
        /// <summary>Only the managed filter. Garbage collections can interrupt the sound.</summary>
        ManagedFilter = 2,
        /// <summary>No device: the caller pulls audio with <see cref="KlangEngine.RenderOffline"/>. For tests and renders.</summary>
        Offline = 3,
    }

    public enum KlangBackendMode : byte
    {
        /// <summary>The native library. In the Editor a missing library is replaced by the silent backend, with a warning.</summary>
        Auto = 0,
        Native = 1,
        /// <summary>No sound, but handles, voice lifetimes and music time behave as usual. For headless servers and tests.</summary>
        Silent = 2,
    }

    /// <summary>Sizes and options of one engine. Start from <see cref="Default"/>. Every pool is allocated once, here.</summary>
    [Serializable]
    public struct KlangEngineConfig
    {
        [Tooltip("0 follows the audio device")] public int sampleRate;
        [Range(64, 512)] public int maxVirtualVoices;
        [Range(64, KlangAbi.KLANG_MAX_REAL_VOICES_1_1), Tooltip("Voices that sound at the same time. The others keep their place in time silently. Each one takes time on the audio thread")] public int maxRealVoices;
        [Range(16, 4096), Tooltip("Playing event instances")] public int maxInstances;
        [Range(1, 4096)] public int maxClips;
        [Range(0, 64), Tooltip("Voice-chat streams")] public int maxStreams;
        [Range(0, 32), Tooltip("Long clips that are decoded while they play. Memory is only taken once a bank has such a clip; 0 is the default of 16")] public int maxMediaStreams;
        [Range(0, 2), Tooltip("0 filters every 3D voice on its own. 1 and 2 mix them into one sound field first, which costs the same for any number of voices")] public int soundfieldOrder;
        [Range(10, 120)] public int telemetryRateHz;
        [Range(-12f, -0.3f), Tooltip("dBTP")] public float limiterCeilingDb;
        [Range(10f, 1000f)] public float limiterReleaseMs;
        [Range(-80f, 12f)] public float masterGainDb;
        [Tooltip("The same seed and the same calls give the same sound. 0 picks one")] public uint randomSeed;
        [Tooltip("Cleaner pitch shifting for twice the sample memory")] public bool highQualityResampling;
        [Tooltip("1 kHz at -20 dBFS into the master bus")] public bool testTone;
        [Tooltip("Full uses the configured voice count. Handheld Lite uses half, up to 40. Ultra Compact mixes 24 directly.")]
        public KlangCapabilityTier tier;
        public KlangOutputMode output;
        public KlangBackendMode backend;
        [Tooltip("Empty: the KlangOutput mixer of the package. Your own group needs the 'Klang Master Output' effect")]
        public AudioMixerGroup? outputGroup;

        /// <summary>An engine for editor preview gives way when the game starts its own.</summary>
        [NonSerialized] public bool preview;

        public static KlangEngineConfig Default => new KlangEngineConfig
        {
            maxVirtualVoices = 512, maxRealVoices = 64, maxInstances = 512, maxClips = 1024, maxStreams = 32, maxMediaStreams = 16, telemetryRateHz = 60,
            limiterCeilingDb = -0.3f, limiterReleaseMs = 80f,
        };

        /// <summary>Replaces zeros, which a new or zeroed struct has, and brings the rest into the range of the ABI.</summary>
        internal readonly KlangEngineConfig Sanitized()
        {
            KlangEngineConfig c = this, d = Default;
            c.maxVirtualVoices = Mathf.Clamp(maxVirtualVoices > 0 ? maxVirtualVoices : d.maxVirtualVoices, 64, 512);
            c.maxRealVoices = Mathf.Clamp(maxRealVoices > 0 ? maxRealVoices : d.maxRealVoices, 64, Mathf.Min((int)KlangAbi.KLANG_MAX_REAL_VOICES_1_1, c.maxVirtualVoices));
            c.maxInstances = Mathf.Clamp(maxInstances > 0 ? maxInstances : d.maxInstances, 16, 4096);
            c.maxClips = Mathf.Clamp(maxClips > 0 ? maxClips : d.maxClips, 1, 4096);
            c.maxStreams = Mathf.Clamp(maxStreams, 0, 64);
            c.maxMediaStreams = Mathf.Clamp(maxMediaStreams > 0 ? maxMediaStreams : d.maxMediaStreams, 1, 32);
            c.soundfieldOrder = Mathf.Clamp(soundfieldOrder, 0, 2);
            c.telemetryRateHz = Mathf.Clamp(telemetryRateHz > 0 ? telemetryRateHz : d.telemetryRateHz, 10, 120);
            c.limiterCeilingDb = limiterCeilingDb < 0f ? Mathf.Clamp(limiterCeilingDb, -12f, -0.3f) : d.limiterCeilingDb;
            c.limiterReleaseMs = limiterReleaseMs > 0f ? Mathf.Clamp(limiterReleaseMs, 10f, 1000f) : d.limiterReleaseMs;
            c.masterGainDb = float.IsFinite(masterGainDb) ? Mathf.Clamp(masterGainDb, -80f, 12f) : 0f;
            return c;
        }
    }
}
