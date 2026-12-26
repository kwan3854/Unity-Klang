#nullable enable
using System;

namespace Klang
{
    /// <summary>The HDR window. All levels in dB; the rule is SPEC_04 section 3.4.</summary>
    [Serializable]
    public struct KlangHdrSettings
    {
        public bool Enabled;
        public float WindowTopDb, WindowSizeDb, MaxTopDb, Strength, AttackMs, HoldMs, ReleaseDbPerSecond, KneeDb;

        public static KlangHdrSettings Default => new KlangHdrSettings
        {
            Enabled = false, WindowTopDb = -14f, WindowSizeDb = 40f, MaxTopDb = 24f, Strength = 1f,
            AttackMs = 10f, HoldMs = 100f, ReleaseDbPerSecond = 20f, KneeDb = 6f
        };
    }

    public interface IKlangHdr
    {
        KlangResult SetHdr(in KlangHdrSettings settings);
        /// <summary>Where the window is now, for meters.</summary>
        bool TryReadHdr(out float windowTopDb, out float windowBottomDb);
    }
}
