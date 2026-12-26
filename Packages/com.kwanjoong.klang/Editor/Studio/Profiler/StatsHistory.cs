#nullable enable
using System;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>The last 60 seconds of engine statistics, sampled up to 60 times a second. Nothing is allocated while it runs.</summary>
    internal sealed class StatsHistory
    {
        public const int Capacity = 3600;
        public const float BudgetMicros = 800f;

        private readonly float[] _micros = new float[Capacity], _sorted = new float[Capacity];
        private int _head;

        public int Count { get; private set; }
        public float P50 { get; private set; }
        public float P95 { get; private set; }
        public float P99 { get; private set; }
        /// <summary>The highest block of the window. The engine's own peak counts too, because it sees every block.</summary>
        public float Peak { get; private set; }
        public int OverBudget { get; private set; }

        public void Add(in KlangEngineStats stats)
        {
            _micros[_head] = float.IsNaN(stats.BlockMicrosLast) ? 0f : stats.BlockMicrosLast;
            _head = (_head + 1) % Capacity;
            if (Count < Capacity) Count++;
        }

        public void Clear() { Count = 0; _head = 0; P50 = P95 = P99 = Peak = 0f; OverBudget = 0; }

        /// <summary>Block time by age: 0 is the oldest sample kept.</summary>
        public float At(int index) => _micros[(_head - Count + index + Capacity) % Capacity];

        public void Summarize(float enginePeak = 0f)
        {
            if (Count == 0) return;
            OverBudget = 0;
            for (int i = 0; i < Count; i++) { _sorted[i] = At(i); if (_sorted[i] > BudgetMicros) OverBudget++; }
            Array.Sort(_sorted, 0, Count);
            P50 = Percentile(0.50f); P95 = Percentile(0.95f); P99 = Percentile(0.99f);
            Peak = Mathf.Max(_sorted[Count - 1], enginePeak);
        }

        /// <summary>Nearest rank: always a value that was measured.</summary>
        private float Percentile(float p) => _sorted[Mathf.Clamp(Mathf.CeilToInt(p * Count) - 1, 0, Count - 1)];
    }
}
