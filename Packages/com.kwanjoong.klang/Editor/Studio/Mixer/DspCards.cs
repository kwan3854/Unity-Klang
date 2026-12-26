#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Names and defaults of the effects a rack can hold.</summary>
    internal static class DspKinds
    {
        public const int MaxSlots = 8, MaxBands = 4;

        public static readonly (string Name, Func<KlangDsp> Create)[] All =
        {
            ("Equalizer", static () => NewEq()), ("Compressor", static () => new KlangCompressorDsp()), ("Reverb", static () => new KlangReverbDsp()),
            ("Delay", static () => new KlangDelayDsp()), ("Saturator", static () => new KlangSaturatorDsp()), ("Radio", static () => new KlangRadioDsp()),
        };

        public static string Name(KlangDsp? dsp) => dsp switch
        {
            KlangEqDsp _ => "Equalizer", KlangCompressorDsp _ => "Compressor", KlangReverbDsp _ => "FDN-8 reverb", KlangDelayDsp _ => "Delay",
            KlangSaturatorDsp _ => "Saturator", KlangRadioDsp _ => "Radio", _ => "Missing effect",
        };

        public static string ShortName(KlangDsp? dsp) => dsp switch
        {
            KlangEqDsp _ => "EQ", KlangCompressorDsp _ => "Comp", KlangReverbDsp _ => "Reverb", KlangDelayDsp _ => "Delay", KlangSaturatorDsp _ => "Sat", KlangRadioDsp _ => "Radio", _ => "Missing",
        };

        private static KlangEqDsp NewEq()
        {
            var eq = new KlangEqDsp();
            eq.bands.Add(new KlangEqDsp.Band { shape = KlangEqDsp.Shape.LowShelf, frequencyHz = 100f, q = 0.7f });
            eq.bands.Add(new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 500f, q = 1f });
            eq.bands.Add(new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 2500f, q = 1f });
            eq.bands.Add(new KlangEqDsp.Band { shape = KlangEqDsp.Shape.HighShelf, frequencyHz = 9000f, q = 0.7f });
            return eq;
        }
    }

    /// <summary>One effect of the selected bus: a picture of what it does, and its controls.</summary>
    internal sealed class DspCard : VisualElement
    {
        private readonly KlangMixerSO _mixer;
        private readonly string _path;
        private readonly DspCurve? _curve;
        private readonly Action _changed;

        /// <param name="path">Serialized path of the slot.</param>
        /// <param name="changed">A value changed.</param>
        /// <param name="move">Moves the slot by -1 or +1; 0 removes it.</param>
        /// <param name="isFixed">Only values can be changed, as in a connected game.</param>
        public DspCard(KlangMixerSO mixer, KlangDsp dsp, string path, Action changed, Action rebuild, Action<int> move, bool isFixed = false)
        {
            _mixer = mixer; _path = path; _changed = changed;
            Dsp = dsp;
            this.Class("klang-card");
            EnableInClassList("klang-card--off", dsp.bypass);
            var lamp = new StudioButton(null, dsp.bypass ? "Off" : "On", "Bypass this effect", () => { StudioAssets.Set(mixer, path + ".bypass", !dsp.bypass); rebuild(); }) { IsOn = !dsp.bypass, name = "bypass" };
            lamp.Class("klang-button--small").style.width = 30;
            Add(new VisualElement().Class("klang-card__head").With(Ui.Text(DspKinds.Name(dsp)), Ui.Spacer(),
                isFixed ? null : new StudioButton(null, "‹", "Move left, earlier in the chain", () => move(-1), "klang-button--quiet").Class("klang-button--small"),
                isFixed ? null : new StudioButton(null, "›", "Move right, later in the chain", () => move(1), "klang-button--quiet").Class("klang-button--small"),
                isFixed ? null : new StudioButton(Icon.Remove, "", "Remove this effect", () => move(0), "klang-button--quiet").Class("klang-button--small"), lamp));
            VisualElement body = new VisualElement().Class("klang-card__body");
            Add(body);
            if (dsp is KlangEqDsp eq) { this.Class("klang-card--wide"); body.Add(new EqEditor(mixer, eq, path, changed, rebuild)); return; }
            body.Add(_curve = new DspCurve(dsp));
            switch (dsp)
            {
                case KlangCompressorDsp c:
                    Bar("Threshold", "thresholdDb", c.thresholdDb, -60f, 0f, -18f, Units.Decibels); Bar("Ratio", "ratio", c.ratio, 1f, 20f, 3f, Ratio, true); Bar("Attack", "attackMs", c.attackMs, 0.1f, 200f, 10f, Units.Milliseconds, true);
                    Bar("Release", "releaseMs", c.releaseMs, 5f, 2000f, 120f, Units.Milliseconds, true); Bar("Knee", "kneeDb", c.kneeDb, 0f, 24f, 6f, Units.Decibels); Bar("Makeup", "makeupDb", c.makeupDb, 0f, 24f, 0f, Units.Decibels);
                    break;
                case KlangReverbDsp r:
                    Bar("Decay", "decaySeconds", r.decaySeconds, 0.2f, 12f, 1.2f, Units.Seconds, true); Bar("Pre-delay", "preDelayMs", r.preDelayMs, 0f, 120f, 12f, Units.Milliseconds); Bar("Damping", "damping", r.damping, 0f, 1f, 0.5f, Units.Percent);
                    Bar("Wet", "wetDb", r.wetDb, -60f, 6f, -12f, Units.Decibels); Check("Follow the room scan", "followRoom", r.followRoom);
                    break;
                case KlangDelayDsp d:
                    Bar("Time", "timeMs", d.timeMs, 1f, 2000f, 250f, Units.Milliseconds, true); Bar("Feedback", "feedback", d.feedback, 0f, 0.95f, 0.3f, Units.Percent); Bar("Wet", "wetDb", d.wetDb, -60f, 6f, -14f, Units.Decibels); Check("Sync to music", "syncToMusic", d.syncToMusic);
                    break;
                case KlangSaturatorDsp s:
                    Bar("Drive", "driveDb", s.driveDb, 0f, 36f, 6f, Units.Decibels); Bar("Tone", "toneHz", s.toneHz, 500f, 20000f, 12000f, Units.Hertz, true); Bar("Output", "outputDb", s.outputDb, -24f, 12f, 0f, Units.Decibels, false, 0f);
                    break;
                case KlangRadioDsp n:
                    Bar("Low cut", "lowCutHz", n.lowCutHz, 50f, 2000f, 350f, Units.Hertz, true); Bar("High cut", "highCutHz", n.highCutHz, 1000f, 12000f, 3200f, Units.Hertz, true); Bar("Drive", "drive", n.drive, 0f, 1f, 0.4f, Units.Percent); Bar("Noise", "noiseDb", n.noiseDb, -80f, -20f, -48f, Units.Decibels);
                    break;
            }

            void Bar(string label, string field, float value, float min, float max, float neutral, Func<float, string> format, bool logarithmic = false, float? origin = null)
            {
                var bar = new ValueBar(label, min, max, neutral, format, origin, logarithmic: logarithmic) { name = field };
                bar.SetWithoutNotify(value);
                bar.Changed += v => { StudioAssets.Set(_mixer, _path + "." + field, v); _curve?.MarkDirtyRepaint(); _changed(); };
                body.Add(bar);
            }

            void Check(string label, string field, bool value)
            {
                var toggle = new Toggle(label) { value = value, name = field };
                toggle.RegisterValueChangedCallback(e => { StudioAssets.Set(_mixer, _path + "." + field, e.newValue); _changed(); });
                body.Add(toggle);
            }

            static string Ratio(float v) => v.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture) + " : 1";
        }

        public KlangDsp Dsp { get; }
        public string Path => _path;
        /// <summary>Live input level and reduction, for the working point of a compressor.</summary>
        public void Feed(float levelDb, float reductionDb) { if (Dsp is KlangCompressorDsp) _curve!.Feed(levelDb, reductionDb); }
    }

    /// <summary>What an effect does to the signal, drawn from its settings.</summary>
    internal sealed class DspCurve : StudioCanvas
    {
        private readonly KlangDsp _dsp;
        private float _level = -144f, _reduction;

        public DspCurve(KlangDsp dsp) { _dsp = dsp; this.Class("klang-curve"); }

        public void Feed(float levelDb, float reductionDb)
        {
            if (Mathf.Abs(levelDb - _level) < 0.05f && Mathf.Abs(reductionDb - _reduction) < 0.05f) return;
            _level = levelDb; _reduction = reductionDb;
            MarkDirtyRepaint();
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            Painter2D p = context.painter2D;
            var r = new Rect(area.xMin + 2f, area.yMin + 3f, area.width - 4f, area.height - 6f);
            switch (_dsp)
            {
                case KlangCompressorDsp c:
                {
                    // Input -60..0 dB to the right, output -60..0 dB up.
                    float X(float db) => r.xMin + r.width * Mathf.Clamp01((db + 60f) / 60f);
                    float Y(float db) => r.yMax - r.height * Mathf.Clamp01((db + 60f) / 60f);
                    p.Line(new Vector2(X(-60f), Y(-60f)), new Vector2(X(0f), Y(0f)), Palette.Grid);
                    p.Dashed(new Vector2(X(c.thresholdDb), r.yMin), new Vector2(X(c.thresholdDb), r.yMax), Palette.Faint);
                    Curve(p, 64, i => new Vector2(X(-60f + i * 60f), Y(-60f + i * 60f - PreviewMath.CompressorReductionDb(c, -60f + i * 60f) + c.makeupDb)));
                    if (_level > -60f) p.Dot(new Vector2(X(_level), Y(_level - _reduction + c.makeupDb)), 3.5f, Palette.Text);
                    context.DrawText((_reduction < 0.05f ? "0.0" : "-" + _reduction.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture)) + " dB", new Vector2(r.xMin + 4f, r.yMin), 10f, StudioPalette.Fade(Palette.Text, 0.7f));
                    break;
                }
                case KlangReverbDsp v:
                {
                    // 3 s to the right, 60 dB down. The faint curve is the treble, which damping shortens.
                    float pre = v.preDelayMs / 3000f;
                    void Tail(float rt60, Color color) => Curve(p, 40, i => new Vector2(r.xMin + r.width * Mathf.Min(1f, pre + i * (1f - pre)), r.yMin + r.height * Mathf.Clamp01(i * (1f - pre) * 3f / rt60)), color, true);
                    Tail(Mathf.Max(0.1f, v.decaySeconds), Palette.Accent);
                    Tail(Mathf.Max(0.05f, v.decaySeconds * Mathf.Lerp(1f, 0.25f, v.damping)), Palette.Virtual);
                    break;
                }
                case KlangDelayDsp d:
                {
                    float gain = 1f, step = Mathf.Max(0.02f, d.timeMs / 2000f);
                    for (float t = 0.02f; t < 1f && gain > 0.01f; t += step) { p.FillRect(new Rect(r.xMin + r.width * t, r.yMax - r.height * gain, 3f, r.height * gain), Palette.Accent, 1f); gain *= Mathf.Max(0.001f, d.feedback); }
                    break;
                }
                case KlangSaturatorDsp s:
                {
                    float drive = PreviewMath.ToLinear(s.driveDb);
                    p.Line(new Vector2(r.xMin, r.yMax), new Vector2(r.xMax, r.yMin), Palette.Grid);
                    Curve(p, 48, i => new Vector2(r.xMin + r.width * i, r.center.y - r.height * 0.48f * (float)(Math.Tanh((i * 2f - 1f) * drive) / Math.Tanh(drive))));
                    break;
                }
                case KlangRadioDsp n:
                {
                    Biquad low = Biquad.Design(KlangEqDsp.Shape.HighPass, n.lowCutHz, 0f, 0.7f, 48000f), high = Biquad.Design(KlangEqDsp.Shape.LowPass, n.highCutHz, 0f, 0.7f, 48000f);
                    Curve(p, 80, i => { float hz = 20f * Mathf.Pow(1000f, i); return new Vector2(r.xMin + r.width * i, r.yMin + r.height * Mathf.Clamp01(-(low.MagnitudeDb(hz, 48000f) + high.MagnitudeDb(hz, 48000f)) / 36f)); });
                    break;
                }
            }
        }

        private void Curve(Painter2D p, int steps, Func<float, Vector2> point, Color? color = null, bool fill = false)
        {
            Color stroke = color ?? Palette.Accent;
            p.strokeColor = stroke; p.lineWidth = 1.8f; p.lineJoin = LineJoin.Round;
            p.BeginPath();
            for (int i = 0; i <= steps; i++) { Vector2 at = point(i / (float)steps); if (i == 0) p.MoveTo(at); else p.LineTo(at); }
            p.Stroke();
            if (!fill) return;
            p.fillColor = StudioPalette.Fade(stroke, 0.14f);
            p.BeginPath();
            p.MoveTo(new Vector2(point(0f).x, contentRect.yMax));
            for (int i = 0; i <= steps; i++) p.LineTo(point(i / (float)steps));
            p.LineTo(new Vector2(point(1f).x, contentRect.yMax));
            p.Fill();
        }
    }
}
