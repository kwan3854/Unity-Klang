#nullable enable
using System;
using Klang.Native;

namespace Klang
{
    /// <summary>The modulation curves in the slots of the native engine. Routes with equal curves share a slot.</summary>
    internal sealed class KlangEventCurves
    {
        private readonly float[]?[] _points = new float[KlangAbi.KLANG_MAX_CURVES][];
        private readonly int[] _users = new int[KlangAbi.KLANG_MAX_CURVES];
        private int _next;

        internal void Clear()
        {
            Array.Clear(_points, 0, _points.Length);
            Array.Clear(_users, 0, _users.Length);
            _next = 0;
        }

        /// <summary>The slot that holds these points, or -1 when all are in use. A new one has to be sent.</summary>
        internal int Take(float[] points, out bool isNew)
        {
            int free = -1;
            isNew = false;
            for (int i = 0; i < _points.Length; i++)
            {
                // Round and round, so a slot that just became free is left alone while a tail may still read it.
                int slot = (_next + i) % _points.Length;
                if (_points[slot] is { } known && points.AsSpan().SequenceEqual(known))
                {
                    _users[slot]++;
                    return slot;
                }

                if (free < 0 && _users[slot] == 0) free = slot;
            }

            if (free < 0) return -1;
            isNew = true;
            _points[free] = points;
            _users[free] = 1;
            _next = (free + 1) % _points.Length;
            return free;
        }

        internal void Release(int slot) => _users[slot]--;

        /// <summary>The engine did not take the points.</summary>
        internal void Forget(int slot)
        {
            _points[slot] = null;
            _users[slot] = 0;
        }
    }
}
