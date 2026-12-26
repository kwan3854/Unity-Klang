#nullable enable
using System;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>The curves of SPEC_04, 5.6, for the preview and for the pictures.</summary>
    internal static class ModulatorShape
    {
        /// <summary>Depth times shape: -1 to 1 for an LFO or a random offset, 0 to 1 for an envelope.</summary>
        /// <param name="seconds">Since the sound started, or since the engine started for one that runs freely.</param>
        /// <param name="released">When the sound was stopped, or a negative number.</param>
        public static float At(KlangModulatorSO m, double seconds, ulong seed = 1, double released = -1.0) => m.depth * m.kind switch
        {
            KlangModulatorSO.Kind.Random => Hash(seed, 0),
            KlangModulatorSO.Kind.Envelope => released >= 0.0 && seconds > released
                ? Envelope(m, released) * (m.releaseMs > 0f ? Mathf.Clamp01(1f - (float)((seconds - released) * 1000.0) / m.releaseMs) : 0f)
                : Envelope(m, seconds),
            _ => Lfo(m, seconds, seed),
        };

        private static float Lfo(KlangModulatorSO m, double seconds, ulong seed)
        {
            double cycles = m.phase + m.rateHz * seconds, whole = Math.Floor(cycles);
            float phase = (float)(cycles - whole);
            switch (m.wave)
            {
                case KlangModulatorSO.Wave.Triangle: return 4f * Mathf.Abs(Fraction(phase - 0.25f) - 0.5f) - 1f;
                case KlangModulatorSO.Wave.Square: return phase < m.pulseWidth ? 1f : -1f;
                case KlangModulatorSO.Wave.Saw: return 2f * phase - 1f;
                case KlangModulatorSO.Wave.SampleHold: return Hash(seed, (ulong)Math.Max(0.0, whole));
                case KlangModulatorSO.Wave.SmoothRandom:
                    float from = Hash(seed, (ulong)Math.Max(0.0, whole)), to = Hash(seed, (ulong)Math.Max(0.0, whole) + 1UL);
                    return from + (to - from) * phase * phase * (3f - 2f * phase);
                default: return Mathf.Sin(2f * Mathf.PI * phase);
            }
        }

        private static float Envelope(KlangModulatorSO m, double seconds)
        {
            float ms = (float)(seconds * 1000.0) - m.delayMs;
            if (ms < 0f) return 0f;
            if (ms < m.attackMs) return ms / m.attackMs;
            ms -= m.attackMs + m.holdMs;
            if (ms < 0f) return 1f;
            return ms < m.decayMs ? Mathf.Lerp(1f, m.sustain, ms / m.decayMs) : m.sustain;
        }

        private static float Fraction(float x) => x - Mathf.Floor(x);

        /// <summary>splitmix64 of seed + index, mapped to [-1, 1).</summary>
        public static float Hash(ulong seed, ulong index)
        {
            unchecked
            {
                ulong z = Mix(seed + index);
                return (float)((z >> 40) * (2.0 / (1UL << 24)) - 1.0);
            }
        }

        public static ulong Mix(ulong x)
        {
            unchecked
            {
                ulong z = x + 0x9E3779B97F4A7C15UL;
                z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9UL;
                z = (z ^ (z >> 27)) * 0x94D049BB133111EBUL;
                return z ^ (z >> 31);
            }
        }

        /// <summary>The usual range of an amount, and how to write it. Filters move in octaves, weights in parts of the whole.</summary>
        public static (float Range, Func<float, string> Format) UnitOf(KlangRtpcCurve.Target target) => target switch
        {
            KlangRtpcCurve.Target.GainDb => (24f, static v => v.ToString("+0.0;-0.0;0.0", System.Globalization.CultureInfo.InvariantCulture) + " dB"),
            KlangRtpcCurve.Target.ReverbSendDb => (24f, static v => v.ToString("+0.0;-0.0;0.0", System.Globalization.CultureInfo.InvariantCulture) + " dB"),
            KlangRtpcCurve.Target.PitchSemitones => (12f, Units.Semitones),
            KlangRtpcCurve.Target.LowPassHz => (5f, static v => v.ToString("+0.0;-0.0;0.0", System.Globalization.CultureInfo.InvariantCulture) + " oct"),
            KlangRtpcCurve.Target.HighPassHz => (5f, static v => v.ToString("+0.0;-0.0;0.0", System.Globalization.CultureInfo.InvariantCulture) + " oct"),
            _ => (1f, Units.Plain),
        };
    }

    /// <summary>What one modulator does to its target over time.</summary>
    internal sealed class ModulatorView : StudioCanvas
    {
        private readonly KlangModulatorRoute _route;

        public ModulatorView(KlangModulatorRoute route)
        {
            _route = route;
            AddToClassList("klang-curve");
            style.height = 62;
            tooltip = "The change this modulator makes, over time. A dashed line marks no change";
        }

        /// <summary>Three periods of an LFO; an envelope with half a second of sustain and its release.</summary>
        public static float Seconds(KlangModulatorSO m) => m.kind == KlangModulatorSO.Kind.Envelope
            ? Mathf.Max(0.05f, (m.delayMs + m.attackMs + m.holdMs + m.decayMs + m.releaseMs) * 0.001f + 0.5f)
            : m.kind == KlangModulatorSO.Kind.Random ? 1f : 3f / Mathf.Max(0.001f, m.rateHz);

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            Painter2D p = context.painter2D;
            KlangModulatorSO? m = _route.modulator;
            if (m == null) { context.DrawText("Choose a modulator", new Vector2(area.xMin + 6f, area.center.y - 6f), 10f, Palette.Virtual); return; }
            Rect whole = area;
            area.height -= 14f; // the caption has a strip of its own
            float reach = Mathf.Max(1e-4f, Mathf.Abs(_route.amount * m.depth)), mid = area.center.y, half = area.height * 0.5f - 5f, seconds = Seconds(m);
            p.Dashed(new Vector2(area.xMin, mid), new Vector2(area.xMax, mid), Palette.Faint);
            if (m.kind == KlangModulatorSO.Kind.Random)
            {
                // One value per start: show ten starts.
                float step = area.width / 10f;
                for (int i = 0; i < 10; i++)
                {
                    float y = mid - half * ModulatorShape.At(m, 0.0, (ulong)i * 977UL + 5UL) * _route.amount / reach;
                    p.Line(new Vector2(area.xMin + (i + 0.5f) * step, mid), new Vector2(area.xMin + (i + 0.5f) * step, y), StudioPalette.Fade(Palette.Accent, 0.5f), 2f);
                    p.Dot(new Vector2(area.xMin + (i + 0.5f) * step, y), 3f, Palette.Accent);
                }
            }
            else
            {
                double released = m.kind == KlangModulatorSO.Kind.Envelope ? seconds - m.releaseMs * 0.001f : -1.0;
                if (released >= 0.0 && m.releaseMs > 0f)
                {
                    float x = area.xMin + area.width * (float)(released / seconds);
                    p.Line(new Vector2(x, area.yMin), new Vector2(x, area.yMax), Palette.Grid);
                    context.DrawText("stop", new Vector2(Mathf.Min(x + 3f, area.xMax - 22f), area.yMin + 1f), 9f, StudioPalette.Fade(Palette.Text, 0.62f));
                }

                p.strokeColor = Palette.Accent; p.lineWidth = 2f; p.lineJoin = LineJoin.Round;
                p.BeginPath();
                int points = Mathf.Clamp((int)area.width, 16, 400);
                for (int i = 0; i <= points; i++)
                {
                    var point = new Vector2(area.xMin + area.width * i / points, mid - half * ModulatorShape.At(m, seconds * i / points, 7UL, released) * _route.amount / reach);
                    if (i == 0) p.MoveTo(point); else p.LineTo(point);
                }

                p.Stroke();
            }

            string text = (m.kind == KlangModulatorSO.Kind.Random ? "10 starts" : Units.Seconds(seconds)) + ",  ± " + ModulatorShape.UnitOf(_route.target).Format(reach).TrimStart('+');
            p.Line(new Vector2(area.xMin, area.yMax), new Vector2(area.xMax, area.yMax), Palette.Grid);
            context.DrawText(text, new Vector2(area.xMin + 4f, whole.yMax - 13f), 9f, StudioPalette.Fade(Palette.Text, 0.72f));
        }
    }
}
