#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Overrides on top of the mixer, blended by weight. Buses that are not listed keep their value.</summary>
    [CreateAssetMenu(menuName = "Klang/Snapshot", fileName = "KlangSnapshot")]
    public sealed class KlangSnapshotSO : KlangAssetSO
    {
        [Serializable] public struct BusOverride { public KlangBusKind bus; public float gainDb, lowPassHz, reverbSendDb; }
        [Range(0, 255), Tooltip("Higher wins when two snapshots set the same bus")] public int priority = 100;
        [Min(0f)] public float fadeInSeconds = 0.5f, fadeOutSeconds = 0.8f;
        public List<BusOverride> overrides = new List<BusOverride>();
    }
}
