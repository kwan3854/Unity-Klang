#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>One game parameter: range, default and how fast it may move.</summary>
    [Serializable] public sealed class KlangParameterDef
    {
        public string name = "Velocity";
        public float min, max = 1f, defaultValue;
        [Min(0f), Tooltip("Units per second; 0 jumps")] public float seekUpPerSecond, seekDownPerSecond;
        [Tooltip("Each sound has its own value")] public bool perInstance = true;
    }

    /// <summary>The game parameters of a bank. In a file of its own, because Unity finds the script of an asset by its file.</summary>
    [CreateAssetMenu(menuName = "Klang/Parameters", fileName = "KlangParameters")]
    public sealed class KlangParametersSO : KlangAssetSO
    {
        public List<KlangParameterDef> parameters = new List<KlangParameterDef>();

        /// <summary>Definitions have no order.</summary>
        public override bool Canonicalize()
        {
            bool changed = base.Canonicalize();
            return Sort(parameters, static (a, b) => string.CompareOrdinal(a?.name ?? "\uFFFF", b?.name ?? "\uFFFF")) || changed;
        }

        protected override void CollectIssues(KlangReport report) => KlangModulationRules.Check(this, report);

        /// <summary>Sorted by id.</summary>
        internal KlangCompiledParameter[] Compile()
        {
            var rows = new KlangCompiledParameter[parameters.Count];
            for (int i = 0; i < rows.Length; i++)
            {
                KlangParameterDef from = parameters[i];
                rows[i] = new KlangCompiledParameter
                {
                    Id = KlangRtpcId.From(from.name), Min = from.min, Max = from.max, Default = from.defaultValue,
                    SeekUpPerSecond = from.seekUpPerSecond, SeekDownPerSecond = from.seekDownPerSecond, PerInstance = from.perInstance ? 1 : 0,
                };
            }

            Array.Sort(rows, static (a, b) => a.Id.Value.CompareTo(b.Id.Value)); // ids differ, so the order is unique
            return rows;
        }
    }
}
