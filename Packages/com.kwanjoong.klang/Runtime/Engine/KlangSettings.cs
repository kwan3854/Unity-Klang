#nullable enable
using Klang.Authoring;
using UnityEngine;

namespace Klang
{
    /// <summary>What <see cref="KlangRuntimeHost"/> starts with. Keep one asset named "KlangSettings" in a Resources folder.</summary>
    [CreateAssetMenu(menuName = "Klang/Settings", fileName = ResourceName)]
    public sealed class KlangSettings : ScriptableObject
    {
        public const string ResourceName = "KlangSettings";

        public KlangBankSO? bank;
        public KlangEngineConfig engine = KlangEngineConfig.Default;

        /// <summary>The project's settings, or null when it has none.</summary>
        public static KlangSettings? Load() => Resources.Load<KlangSettings>(ResourceName);
    }
}
