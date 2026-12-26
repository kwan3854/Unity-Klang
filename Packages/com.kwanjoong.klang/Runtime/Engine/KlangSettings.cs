#nullable enable
using Klang.Authoring;
using UnityEngine;

namespace Klang
{
    /// <summary>Who may connect Klang Studio to a development build.</summary>
    public enum KlangLiveLinkMode : byte
    {
        Off = 0,
        /// <summary>Programs on the same machine, or on the computer that a phone is plugged into.</summary>
        Local = 1,
        /// <summary>Other machines too. Needs a shared secret.</summary>
        Network = 2,
    }

    /// <summary>What <see cref="KlangRuntimeHost"/> starts with. Keep one asset named "KlangSettings" in a Resources folder.</summary>
    [CreateAssetMenu(menuName = "Klang/Settings", fileName = ResourceName)]
    public sealed class KlangSettings : ScriptableObject
    {
        public const string ResourceName = "KlangSettings";

        public KlangBankSO? bank;
        public KlangEngineConfig engine = KlangEngineConfig.Default;
        [Tooltip("Klang Studio can connect to development builds. Release builds do not contain this at all")] public KlangLiveLinkMode liveLink = KlangLiveLinkMode.Off;

        /// <summary>The project's settings, or null when it has none.</summary>
        public static KlangSettings? Load() => Resources.Load<KlangSettings>(ResourceName);
    }
}
