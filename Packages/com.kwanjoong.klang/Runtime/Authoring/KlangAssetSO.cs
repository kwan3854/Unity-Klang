#nullable enable
using System;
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
        protected virtual void OnValidate() => _id = default;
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
    }
}
