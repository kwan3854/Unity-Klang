#nullable enable
using System;

namespace Klang
{
    /// <summary>The bag of one shuffle node. Unmanaged and small, so a node can keep one per emitter.</summary>
    internal struct KlangShuffleBag
    {
        /// <summary>Bit n: child n has not been played in this round.</summary>
        internal ulong Left;
        /// <summary>Picks so far, the index into the random sequence.</summary>
        internal ulong Draws;
        /// <summary>The last eight picks plus one, a byte each, the newest lowest. 0 is no pick.</summary>
        internal ulong Recent;
    }

    /// <summary>
    /// SPEC_04 section 5.3: every child once before any repeats, and none of the last picks, not even across two rounds. The
    /// same seed gives the same order on every platform.
    /// </summary>
    internal static class KlangShuffle
    {
        internal const int MaxChildren = 64, MaxNoRepeat = 8;

        internal static int Next(ref KlangShuffleBag bag, int count, int noRepeat, ulong seed)
        {
            if (count < 2) return 0;
            count = Math.Min(count, MaxChildren);
            noRepeat = Math.Min(Math.Min(noRepeat, MaxNoRepeat), count - 1);
            ulong all = count == 64 ? ulong.MaxValue : (1UL << count) - 1UL;
            bag.Left &= all; // a live edit may have taken children away
            if (bag.Left == 0UL) bag.Left = all;
            ulong eligible = bag.Left;
            for (int i = 0; i < noRepeat; i++)
            {
                int last = (int)(bag.Recent >> (8 * i)) & 0xFF;
                if (last != 0) eligible &= ~(1UL << (last - 1));
            }

            // Never empty by the rule itself; only an edit in the middle of a round can get here.
            if (eligible == 0UL) eligible = bag.Left;
            int pick = Bit(eligible, (int)(((SplitMix(seed + bag.Draws++) >> 32) * (ulong)Count(eligible)) >> 32));
            bag.Left &= ~(1UL << pick);
            bag.Recent = (bag.Recent << 8) | (uint)(pick + 1);
            return pick;
        }

        /// <summary>splitmix64, the generator of the native random modulators.</summary>
        internal static ulong SplitMix(ulong x)
        {
            x += 0x9E3779B97F4A7C15UL;
            x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9UL;
            x = (x ^ (x >> 27)) * 0x94D049BB133111EBUL;
            return x ^ (x >> 31);
        }

        private static int Count(ulong bits)
        {
            int count = 0;
            for (; bits != 0UL; bits &= bits - 1UL) count++;
            return count;
        }

        /// <summary>The index of the k-th set bit.</summary>
        private static int Bit(ulong bits, int k)
        {
            for (; k > 0; k--) bits &= bits - 1UL;
            int index = 0;
            while ((bits & 1UL) == 0UL) { bits >>= 1; index++; }
            return index;
        }
    }

    /// <summary>
    /// A value per emitter in a fixed table with 8 probes, like the one of the native engine. When all 8 are in use, the one
    /// that was asked for longest ago is forgotten, so a game may create emitters for ever.
    /// </summary>
    internal sealed class KlangEmitterTable<T> where T : unmanaged
    {
        private const int Capacity = 256, Probes = 8;
        private readonly ulong[] _emitters = new ulong[Capacity];
        private readonly uint[] _used = new uint[Capacity]; // 0 is a free place
        private readonly T[] _values = new T[Capacity];
        private readonly T _empty;
        private uint _time;

        internal KlangEmitterTable(T empty)
        {
            _empty = empty;
            Clear();
        }

        internal void Clear()
        {
            Array.Clear(_used, 0, Capacity);
            Array.Fill(_values, _empty);
            _time = 0;
        }

        internal ref T Get(ulong emitter)
        {
            int first = (int)(KlangShuffle.SplitMix(emitter) & (Capacity - 1)), oldest = first;
            _time++;
            for (int i = 0; i < Probes; i++)
            {
                int at = (first + i) & (Capacity - 1);
                if (_used[at] != 0 && _emitters[at] == emitter)
                {
                    _used[at] = _time;
                    return ref _values[at];
                }

                if (_used[at] < _used[oldest]) oldest = at;
            }

            _used[oldest] = _time;
            _emitters[oldest] = emitter;
            _values[oldest] = _empty;
            return ref _values[oldest];
        }
    }
}
