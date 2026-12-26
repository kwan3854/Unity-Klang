#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Base of every Klang asset: a readable key whose hash is the runtime id.</summary>
    public abstract class KlangAssetSO : ScriptableObject
    {
        [SerializeField, Tooltip("Unique, readable, stable: Foley/Pot/Hit")] private string _key = "";
        [NonSerialized] private KlangId _id;

        public string Key => _key;
        public KlangId Id => _id.IsValid ? _id : _id = KlangId.From(_key);

        /// <summary>Renames the asset for the runtime. Every reference by id must change with it.</summary>
        public void SetKey(string key)
        {
            _key = KlangKey.Normalize(key);
            Invalidate();
        }

        /// <summary>Drops the cached id and lookup tables. Call it after changing fields from code; the Inspector does it itself.</summary>
        public virtual void Invalidate() => _id = default;

        /// <summary>Reports every problem of this asset alone. It changes nothing.</summary>
        public void Validate(KlangReport report)
        {
            report.Begin(this);
            string? problem = KlangKey.Problem(_key);
            if (problem != null) report.Error(_key.Length == 0 ? KlangIssueCode.MissingKey : KlangIssueCode.InvalidKey, "key", problem);
            CollectIssues(report);
            report.Begin(null);
        }

        /// <summary>
        /// Puts lists without a meaningful order into a fixed order, so that the same content always gives the same file.
        /// The Editor calls it before every save. True when something moved.
        /// </summary>
        public virtual bool Canonicalize()
        {
            string key = KlangKey.Normalize(_key);
            if (string.Equals(key, _key, StringComparison.Ordinal)) return false;
            SetKey(key);
            return true;
        }

        protected virtual void CollectIssues(KlangReport report) { }

        protected virtual void OnValidate() => Invalidate();

        /// <summary>Stable insertion sort: lists are nearly always sorted already, and equal items must not swap. True when an item moved.</summary>
        internal static bool Sort<T>(List<T> list, Comparison<T> comparison)
        {
            bool moved = false;
            for (int i = 1; i < list.Count; i++)
            {
                T item = list[i];
                int at = i;
                while (at > 0 && comparison(list[at - 1], item) > 0) { list[at] = list[at - 1]; at--; }
                if (at == i) continue;
                list[at] = item;
                moved = true;
            }

            return moved;
        }

        /// <summary>Orders assets by key; empty slots go last.</summary>
        internal static int ByKey(KlangAssetSO? a, KlangAssetSO? b)
        {
            if (a == null || b == null) return (a == null ? 1 : 0) - (b == null ? 1 : 0);
            return string.CompareOrdinal(a.Key, b.Key);
        }
    }

    [Serializable] public struct KlangRange
    {
        public float min, max;
        public KlangRange(float min, float max) { this.min = min; this.max = max; }
    }

    /// <summary>Maps one parameter to one target. Baked to a 64-point table, so no AnimationCurve runs at runtime.</summary>
    [Serializable] public sealed class KlangRtpcCurve
    {
        public enum Target : byte { GainDb, PitchSemitones, LowPassHz, HighPassHz, ReverbSendDb, NodeWeight, SynthBrightness, SynthDamping }
        public string parameter = "Velocity";
        public Target target;
        [Tooltip("Node id, or 0 for the whole event")] public int nodeId;
        public AnimationCurve curve = AnimationCurve.Linear(0f, 0f, 1f, 1f);
        [Min(0f)] public float smoothingSeconds = 0.02f;

        /// <summary>The value that leaves a target unchanged, used for a curve without keys.</summary>
        public static float Neutral(Target target) => target switch
        {
            Target.LowPassHz => KlangUnits.OpenLowPassHz,
            Target.NodeWeight => 1f,
            Target.SynthBrightness => 1f,
            Target.SynthDamping => 1f,
            _ => 0f,
        };

        internal static int Compare(KlangRtpcCurve? a, KlangRtpcCurve? b)
        {
            if (a == null || b == null) return (a == null ? 1 : 0) - (b == null ? 1 : 0);
            int order = string.CompareOrdinal(a.parameter, b.parameter);
            if (order == 0) order = a.target.CompareTo(b.target);
            return order != 0 ? order : a.nodeId.CompareTo(b.nodeId);
        }
    }
}
