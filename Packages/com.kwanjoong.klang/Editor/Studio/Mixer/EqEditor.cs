#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The 4-band equalizer: the summed response with one handle per band. Drag a handle for frequency and gain, use the
    /// wheel for Q, double-click for 0 dB. The bars below edit the same band by number.
    /// </summary>
    internal sealed class EqEditor : VisualElement
    {
        private const float RangeDb = 18f, MinHz = 20f, MaxHz = 20000f;
        private readonly KlangMixerSO _mixer;
        private readonly KlangEqDsp _eq;
        private readonly string _path;
        private readonly Action _changed, _rebuild;
        private readonly ValueBar _hz, _gain, _q;
        private readonly EnumField _shape;
        private readonly Response _response;
        private int _band;

        public EqEditor(KlangMixerSO mixer, KlangEqDsp eq, string path, Action changed, Action rebuild)
        {
            _mixer = mixer; _eq = eq; _path = path; _changed = changed; _rebuild = rebuild;
            Add(_response = new Response(this));
            _shape = new EnumField(KlangEqDsp.Shape.Peak) { tooltip = "Shape of the selected band" };
            _shape.style.width = 92; _shape.style.flexShrink = 0;
            _shape.RegisterValueChangedCallback(e => { StudioAssets.Set(_mixer, Band("shape"), (int)(KlangEqDsp.Shape)e.newValue); Edited(); });
            _hz = Bar("Frequency", MinHz, MaxHz, 1000f, Units.Hertz, "frequencyHz", true, null);
            _gain = Bar("Gain", -RangeDb, RangeDb, 0f, Units.Decibels, "gainDb", false, 0f);
            _q = Bar("Q", 0.1f, 12f, 0.7f, Units.Plain, "q", true, null);
            VisualElement left = new VisualElement { style = { width = 100, flexShrink = 0 } }.With(_shape,
                Ui.Row(new StudioButton(Icon.Plus, "", "Add a band (up to 4)", AddBand) { name = "add-band" }, new StudioButton(Icon.Remove, "", "Remove the selected band", RemoveBand) { name = "remove-band" }));
            Add(new VisualElement { style = { flexDirection = FlexDirection.Row } }.With(left, new VisualElement().Class("klang-grow").With(_hz, _gain, _q)));
            Select(0);
        }

        public int SelectedBand => _band;
        private string Band(string field) => _path + ".bands.Array.data[" + _band + "]." + field;

        private ValueBar Bar(string label, float min, float max, float neutral, Func<float, string> format, string field, bool logarithmic, float? origin)
        {
            var bar = new ValueBar(label, min, max, neutral, format, origin, logarithmic: logarithmic) { name = field };
            bar.Changed += v => { if (_eq.bands.Count == 0) return; StudioAssets.Set(_mixer, Band(field), v); Edited(); };
            return bar;
        }

        private void Edited() { _response.MarkDirtyRepaint(); _changed(); }

        public void Select(int band)
        {
            _band = Mathf.Clamp(band, 0, Mathf.Max(0, _eq.bands.Count - 1));
            bool any = _eq.bands.Count > 0;
            KlangEqDsp.Band b = any ? _eq.bands[_band] : default;
            _shape.SetValueWithoutNotify(b.shape);
            _hz.SetWithoutNotify(any ? b.frequencyHz : 1000f); _gain.SetWithoutNotify(b.gainDb); _q.SetWithoutNotify(any ? b.q : 0.7f);
            foreach (VisualElement e in new VisualElement[] { _shape, _hz, _q }) e.SetEnabled(any);
            _gain.SetEnabled(any && HasGain(b.shape));
            _response.MarkDirtyRepaint();
        }

        private static bool HasGain(KlangEqDsp.Shape shape) => shape != KlangEqDsp.Shape.LowPass && shape != KlangEqDsp.Shape.HighPass;

        private void AddBand()
        {
            if (_eq.bands.Count >= DspKinds.MaxBands) return;
            EventGraph.Edit(_mixer, "Add Band", () => _eq.bands.Add(new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 1000f, q = 1f }));
            _rebuild();
        }

        private void RemoveBand()
        {
            if (_eq.bands.Count == 0) return;
            EventGraph.Edit(_mixer, "Remove Band", () => _eq.bands.RemoveAt(_band));
            _rebuild();
        }

        private void Move(float hz, float gainDb)
        {
            StudioAssets.Set(_mixer, Band("frequencyHz"), Mathf.Clamp(hz, MinHz, MaxHz));
            if (HasGain(_eq.bands[_band].shape)) StudioAssets.Set(_mixer, Band("gainDb"), Mathf.Clamp(gainDb, -RangeDb, RangeDb));
            Select(_band);
            _changed();
        }

        private void ScaleQ(float factor)
        {
            StudioAssets.Set(_mixer, Band("q"), Mathf.Clamp(_eq.bands[_band].q * factor, 0.1f, 12f));
            Select(_band);
            _changed();
        }

        private sealed class Response : DragControl
        {
            private readonly EqEditor _owner;
            private readonly Plot _plot;

            public Response(EqEditor owner)
            {
                _owner = owner;
                name = "eq-response";
                this.Class("klang-curve", "klang-curve--eq");
                tooltip = "Drag a handle: left and right for frequency, up and down for gain. Wheel for Q. Double-click for 0 dB";
                Add(_plot = new Plot(this) { style = { flexGrow = 1 } });
                RegisterCallback<WheelEvent>(e => { if (_owner._eq.bands.Count == 0) return; _owner.ScaleQ(e.delta.y > 0f ? 0.9f : 1.111f); e.StopPropagation(); });
            }

            public new void MarkDirtyRepaint() => _plot.MarkDirtyRepaint();

            private Rect Area => new Rect(4f, 4f, Mathf.Max(1f, layout.width - 8f), Mathf.Max(1f, layout.height - 18f));
            private static float UnitOf(float hz) => Mathf.Log(Mathf.Clamp(hz, MinHz, MaxHz) / MinHz) / Mathf.Log(MaxHz / MinHz);
            private static float HzOf(float unit) => MinHz * Mathf.Pow(MaxHz / MinHz, Mathf.Clamp01(unit));
            private Vector2 Handle(in KlangEqDsp.Band b) => new Vector2(Area.xMin + Area.width * UnitOf(b.frequencyHz), Area.center.y - Area.height * 0.5f * Mathf.Clamp((HasGain(b.shape) ? b.gainDb : 0f) / RangeDb, -1f, 1f));

            protected override bool Press(Vector2 local)
            {
                int nearest = -1;
                float best = float.MaxValue;
                for (int i = 0; i < _owner._eq.bands.Count; i++)
                {
                    float d = Vector2.Distance(Handle(_owner._eq.bands[i]), local);
                    if (d < best) { best = d; nearest = i; }
                }
                if (nearest >= 0) _owner.Select(nearest);
                return false;
            }

            protected override void Drag(Vector2 delta, Vector2 local, bool fine)
            {
                if (_owner._eq.bands.Count == 0) return;
                KlangEqDsp.Band b = _owner._eq.bands[_owner._band];
                _owner.Move(HzOf(UnitOf(b.frequencyHz) + delta.x / Area.width), b.gainDb - delta.y / (Area.height * 0.5f) * RangeDb);
            }

            protected override void Reset() { if (_owner._eq.bands.Count > 0) _owner.Move(_owner._eq.bands[_owner._band].frequencyHz, 0f); }
            protected override void Nudge(Vector2Int direction, bool fine) => Drag(new Vector2(direction.x, -direction.y) * (fine ? 0.5f : 4f), default, fine);
            protected override void Confirm() => _owner.Select((_owner._band + 1) % Mathf.Max(1, _owner._eq.bands.Count));

            private sealed class Plot : StudioCanvas
            {
                private static readonly float[] Lines = { 50f, 100f, 200f, 500f, 1000f, 2000f, 5000f, 10000f };
                private readonly Response _owner;
                public Plot(Response owner) { _owner = owner; pickingMode = PickingMode.Ignore; }

                protected override void Draw(MeshGenerationContext context, Rect full)
                {
                    Painter2D p = context.painter2D;
                    Rect area = _owner.Area;
                    IReadOnlyList<KlangEqDsp.Band> bands = _owner._owner._eq.bands;
                    foreach (float hz in Lines)
                    {
                        float x = area.xMin + area.width * UnitOf(hz);
                        p.Line(new Vector2(x, area.yMin), new Vector2(x, area.yMax), Palette.Grid);
                        if (hz == 100f || hz == 1000f || hz == 10000f) context.DrawText(hz < 1000f ? "100" : hz < 10000f ? "1k" : "10k", new Vector2(x - 7f, area.yMax), 9f, StudioPalette.Fade(Palette.Text, 0.62f));
                    }
                    for (int db = -12; db <= 12; db += 6) p.Line(new Vector2(area.xMin, Y(db)), new Vector2(area.xMax, Y(db)), db == 0 ? Palette.Faint : Palette.Grid);

                    var filters = new Biquad[bands.Count];
                    for (int i = 0; i < filters.Length; i++) filters[i] = Biquad.Design(bands[i].shape, bands[i].frequencyHz, bands[i].gainDb, Mathf.Max(0.1f, bands[i].q), 48000f);
                    const int steps = 160;
                    var points = new Vector2[steps + 1];
                    for (int i = 0; i <= steps; i++)
                    {
                        float hz = HzOf(i / (float)steps), sum = 0f;
                        foreach (Biquad f in filters) sum += f.MagnitudeDb(hz, 48000f);
                        points[i] = new Vector2(area.xMin + area.width * i / steps, Y(sum));
                    }
                    p.fillColor = StudioPalette.Fade(Palette.Accent, 0.16f);
                    p.BeginPath(); p.MoveTo(new Vector2(area.xMin, Y(0f))); foreach (Vector2 v in points) p.LineTo(v); p.LineTo(new Vector2(area.xMax, Y(0f))); p.ClosePath(); p.Fill();
                    p.strokeColor = Palette.Accent; p.lineWidth = 1.8f; p.lineJoin = LineJoin.Round;
                    p.BeginPath(); p.MoveTo(points[0]); for (int i = 1; i <= steps; i++) p.LineTo(points[i]); p.Stroke();

                    for (int i = 0; i < bands.Count; i++)
                    {
                        Vector2 at = _owner.Handle(bands[i]);
                        bool selected = i == _owner._owner._band;
                        p.Dot(at, 8f, Palette.Well);
                        p.Dot(at, 7f, selected ? Palette.Accent : Palette.Virtual);
                        context.DrawText((i + 1).ToString(), at - new Vector2(2.8f, 6f), 10f, Palette.Well);
                    }

                    float Y(float db) => area.center.y - area.height * 0.5f * Mathf.Clamp(db / RangeDb, -1f, 1f);
                }
            }
        }
    }
}
