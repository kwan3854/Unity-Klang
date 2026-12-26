#nullable enable
using System;
using System.Runtime.InteropServices;

namespace Klang
{
    /// <summary>Render time per audio block over the last few seconds, in microseconds.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCpuStats { public float P50, P95, P99, Peak; public int Samples; }

    /// <summary>A beat or bar of the music. <see cref="Sample"/> is its exact time; the call itself comes up to a frame later.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangBeat
    {
        public readonly KlangId Segment;
        public readonly int Bar, Beat;
        public readonly long Sample;
        public KlangBeat(KlangId segment, int bar, int beat, long sample) { Segment = segment; Bar = bar; Beat = beat; Sample = sample; }
    }

    /// <summary>The last 512 values, also kept in order, so percentiles are a lookup and nothing is sorted or allocated.</summary>
    internal sealed class KlangPercentiles
    {
        private const int Capacity = 512;
        private readonly float[] _ring = new float[Capacity], _sorted = new float[Capacity];
        private int _next, _count;

        internal void Clear() => _next = _count = 0;

        internal void Add(float value)
        {
            if (!float.IsFinite(value)) return;
            if (_count == Capacity)
            {
                int old = LowerBound(_ring[_next]);
                Array.Copy(_sorted, old + 1, _sorted, old, --_count - old);
            }

            int at = LowerBound(value);
            Array.Copy(_sorted, at, _sorted, at + 1, _count - at);
            _sorted[at] = value;
            _count++;
            _ring[_next] = value;
            _next = (_next + 1) % Capacity;
        }

        private int LowerBound(float value)
        {
            int low = 0, high = _count;
            while (low < high)
            {
                int middle = (low + high) >> 1;
                if (_sorted[middle] < value) low = middle + 1;
                else high = middle;
            }

            return low;
        }

        /// <summary>Nearest rank: the smallest value that at least this share of the samples does not exceed.</summary>
        private float At(double share) => _sorted[Math.Max(0, (int)Math.Ceiling(share * _count) - 1)];

        internal bool TryRead(out KlangCpuStats stats)
        {
            stats = default;
            if (_count == 0) return false;
            stats = new KlangCpuStats { P50 = At(0.5), P95 = At(0.95), P99 = At(0.99), Peak = _sorted[_count - 1], Samples = _count };
            return true;
        }
    }
}
