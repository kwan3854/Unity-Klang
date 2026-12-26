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
        [Serializable] public struct BusOverride { public KlangBusKind bus; public float gainDb; [Tooltip("0 is off")] public float lowPassHz; public float reverbSendDb; }
        [Range(0, 255), Tooltip("Higher wins when two snapshots set the same bus")] public int priority = 100;
        [Min(0f)] public float fadeInSeconds = 0.5f, fadeOutSeconds = 0.8f;
        public List<BusOverride> overrides = new List<BusOverride>();

        public override bool Canonicalize()
        {
            bool renamed = base.Canonicalize();
            return Sort(overrides, static (a, b) => a.bus.CompareTo(b.bus)) || renamed;
        }

        protected override void CollectIssues(KlangReport report)
        {
            report.Range("priority", priority, 0, 255);
            report.Range("fadeInSeconds", fadeInSeconds, 0f, 600f);
            report.Range("fadeOutSeconds", fadeOutSeconds, 0f, 600f);
            var seen = new HashSet<KlangBusKind>();
            foreach (BusOverride item in overrides)
            {
                string at = "overrides[" + item.bus + "]";
                if ((int)item.bus > 31) report.Error(KlangIssueCode.OutOfRange, at, "bus ids run from 0 to 31");
                if (!seen.Add(item.bus)) report.Error(KlangIssueCode.DuplicateEntry, at, "the bus is listed twice");
                report.Range(at + ".gainDb", item.gainDb, -80f, 12f);
                report.Range(at + ".reverbSendDb", item.reverbSendDb, -80f, 12f);
                report.Range(at + ".lowPassHz", item.lowPassHz, 0f, KlangUnits.OpenLowPassHz);
            }
        }
    }
}
