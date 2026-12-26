#nullable enable
using System;
using System.Runtime.CompilerServices;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Turns an AnimationCurve into evenly spaced points, and reads them back without allocating or calling into Unity.</summary>
    public static class KlangCurveTable
    {
        /// <summary>Points of one parameter curve.</summary>
        public const int RtpcPoints = 64;
        /// <summary>KLANG_ROLLOFF_CURVE_POINTS.</summary>
        public const int RolloffPoints = 32;

        /// <summary>
        /// Samples the curve from its first to its last key. Without keys, or where the curve is not finite, the points take
        /// <paramref name="neutral"/>. Outside the keys a baked curve holds its end values; wrap modes are not baked.
        /// </summary>
        public static void Bake(AnimationCurve? curve, Span<float> points, float neutral, out float min, out float max)
        {
            int keys = curve == null ? 0 : curve.length;
            min = keys == 0 ? 0f : KlangUnits.Finite(curve![0].time, 0f);
            max = keys == 0 ? 1f : KlangUnits.Finite(curve![keys - 1].time, min);
            for (int i = 0; i < points.Length; i++)
            {
                float x = i == points.Length - 1 ? max : min + (max - min) * i / (points.Length - 1);
                points[i] = keys == 0 ? neutral : KlangUnits.Finite(curve!.Evaluate(x), neutral);
            }
        }

        /// <summary>
        /// Samples a distance curve over its own key range and makes it a valid native curve: 1 at the minimum distance, 0 at
        /// the maximum, never rising. True when that changed the authored shape by more than 1 %.
        /// </summary>
        public static bool BakeRolloff(AnimationCurve? curve, Span<float> points)
        {
            Bake(curve, points, 0f, out _, out _);
            bool changed = false;
            float previous = 1f;
            for (int i = 0; i < points.Length; i++)
            {
                float value = i == 0 ? 1f : i == points.Length - 1 ? 0f : Mathf.Clamp(points[i], 0f, previous);
                changed |= Mathf.Abs(value - points[i]) > 0.01f;
                points[i] = previous = value;
            }

            return changed;
        }

        /// <summary>Linear interpolation, held at both ends. NaN reads the first point. No allocation, no throw.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static float Sample(ReadOnlySpan<float> points, float min, float max, float x)
        {
            if (points.IsEmpty) return 0f;
            // Written so that NaN and an empty range fail the first test.
            if (!(x > min) || !(max > min)) return points[0];
            if (x >= max) return points[points.Length - 1];
            float position = (x - min) / (max - min) * (points.Length - 1);
            int index = Math.Min((int)position, points.Length - 2);
            if (index < 0) return points[0];
            return points[index] + (points[index + 1] - points[index]) * (position - index);
        }
    }

    /// <summary>Unit conversions that always give a finite result.</summary>
    public static class KlangUnits
    {
        /// <summary>A low-pass at or above this is off (<c>lowpass_hz</c> in klang.h).</summary>
        public const float OpenLowPassHz = 22000f;
        /// <summary>Levels at or below this are silence, as the tooltips of the assets say.</summary>
        public const float SilenceDb = -80f;

        public static float Finite(float value, float fallback) => float.IsNaN(value) || float.IsInfinity(value) ? fallback : value;

        /// <summary>Clamps, and replaces NaN and infinity by <paramref name="fallback"/>.</summary>
        public static float Clamp(float value, float min, float max, float fallback) => Mathf.Clamp(Finite(value, fallback), min, max);

        /// <summary>dB to a linear gain of 0 to 4, the range of klang.h.</summary>
        public static float Gain(float decibels)
        {
            float db = Finite(decibels, SilenceDb);
            return db <= SilenceDb ? 0f : Mathf.Min(Mathf.Pow(10f, db * 0.05f), 4f);
        }

        public static float Decibels(float gain) => gain > 1e-4f ? 20f * Mathf.Log10(gain) : SilenceDb;
    }
}
