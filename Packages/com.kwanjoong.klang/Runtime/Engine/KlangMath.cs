#nullable enable
using System;
using System.Runtime.CompilerServices;
using UnityEngine;

namespace Klang
{
    internal static class KlangMath
    {
        internal const float SilenceDb = -80f;

        /// <summary>Faders end in silence: -80 dB and below is 0.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        internal static float DbToGain(float decibels) => decibels <= SilenceDb ? 0f : MathF.Pow(10f, decibels * 0.05f);

        internal static float GainToDb(float gain) => gain > 1e-7f ? 20f * MathF.Log10(gain) : -144f;

        /// <summary>The position of a fader with this gain. Silence is the end of its travel, -80 dB.</summary>
        internal static float GainToFaderDb(float gain) => MathF.Max(SilenceDb, GainToDb(gain));

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        internal static bool IsFinite(in Vector3 v) => float.IsFinite(v.x) && float.IsFinite(v.y) && float.IsFinite(v.z);

        /// <summary>xorshift32, the generator of SPEC_02. The state is never 0.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        internal static uint Next(ref uint state)
        {
            uint x = state == 0 ? 1u : state;
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            return state = x;
        }

        /// <summary>0 to just below 1.</summary>
        internal static float NextFloat(ref uint state) => (Next(ref state) >> 8) * (1f / 16777216f);

        /// <summary>0 to count - 1, by multiply-high.</summary>
        internal static int NextIndex(ref uint state, int count) => (int)(((ulong)Next(ref state) * (uint)count) >> 32);

        internal static float NextRange(ref uint state, float min, float max) => min + (max - min) * NextFloat(ref state);
    }
}
