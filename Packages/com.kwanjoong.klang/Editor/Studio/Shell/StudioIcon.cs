#nullable enable
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    internal enum Icon
    {
        Play, Stop, Loop, Reroll, Mute, SoloClear, Search, Plus, Remove, More, Warning, Check, Record, Target, Pencil, Copy, Mirror, Ping, Save,
        Event, Matrix, Mixer, Music, Profiler, Sample, Random, Sequence, Switch, Blend, Timeline, ModalSynth, ContinuousSynth, Metronome, Unknown,
        Shuffle, Device, Link, Chevron, Modulator, Parameters,
    }

    /// <summary>A line icon on a 16 x 16 grid, drawn in the current text colour. One set for all tabs, crisp at any scale, right in both themes.</summary>
    internal sealed class StudioIcon : VisualElement
    {
        private Icon _shape;

        public StudioIcon(Icon glyph)
        {
            _shape = glyph;
            pickingMode = PickingMode.Ignore;
            AddToClassList("klang-icon");
            generateVisualContent += Draw;
        }

        public Icon Shape { get => _shape; set { if (_shape == value) return; _shape = value; MarkDirtyRepaint(); } }

        private void Draw(MeshGenerationContext context)
        {
            Rect area = contentRect;
            float size = Mathf.Min(area.width, area.height);
            if (size < 1f) return;
            Painter2D p = context.painter2D;
            float k = size / 16f;
            Vector2 origin = area.center - new Vector2(size, size) * 0.5f;
            Color color = resolvedStyle.color;
            p.strokeColor = color; p.fillColor = color; p.lineWidth = 1.4f * k;
            p.lineCap = LineCap.Round; p.lineJoin = LineJoin.Round;

            switch (_shape)
            {
                case Icon.Play: Poly(true, 4.5f, 2.8f, 13f, 8f, 4.5f, 13.2f); break;
                case Icon.Stop: Poly(true, 4f, 4f, 12f, 4f, 12f, 12f, 4f, 12f); break;
                case Icon.Record: Circle(8f, 8f, 4.5f, true); break;
                case Icon.Loop: Arc(8f, 8f, 5f, 40f, 320f); Poly(true, 10.2f, 5.4f, 14.4f, 5.4f, 12.2f, 1.6f); break;
                case Icon.Reroll: Poly(false, 3f, 3f, 13f, 3f, 13f, 13f, 3f, 13f); Circle(6f, 6f, 1.1f, true); Circle(10f, 10f, 1.1f, true); Circle(10f, 6f, 1.1f, true); Circle(6f, 10f, 1.1f, true); break;
                case Icon.Mute: Poly(true, 2.5f, 6f, 5f, 6f, 8.5f, 3f, 8.5f, 13f, 5f, 10f, 2.5f, 10f); Line(10.8f, 6f, 14f, 10f); Line(14f, 6f, 10.8f, 10f); break;
                case Icon.SoloClear: Arc(8f, 8f, 5.4f, 0f, 360f); Line(5.8f, 5.8f, 10.2f, 10.2f); Line(10.2f, 5.8f, 5.8f, 10.2f); break;
                case Icon.Search: Circle(7f, 7f, 4f, false); Line(10f, 10f, 13.5f, 13.5f); break;
                case Icon.Plus: Line(8f, 3.5f, 8f, 12.5f); Line(3.5f, 8f, 12.5f, 8f); break;
                case Icon.Remove: Line(4.5f, 4.5f, 11.5f, 11.5f); Line(11.5f, 4.5f, 4.5f, 11.5f); break;
                case Icon.More: Circle(3.5f, 8f, 1.2f, true); Circle(8f, 8f, 1.2f, true); Circle(12.5f, 8f, 1.2f, true); break;
                case Icon.Warning: Poly(false, 8f, 2.5f, 14f, 13f, 2f, 13f); Line(8f, 6.4f, 8f, 9.4f); Circle(8f, 11.2f, 0.7f, true); break;
                case Icon.Check: Line(3.5f, 8.5f, 6.8f, 11.8f, 12.8f, 4.4f); break;
                case Icon.Target: Circle(8f, 8f, 4.2f, false); Line(8f, 1.5f, 8f, 5f); Line(8f, 11f, 8f, 14.5f); Line(1.5f, 8f, 5f, 8f); Line(11f, 8f, 14.5f, 8f); break;
                case Icon.Pencil: Poly(false, 3f, 13f, 3.6f, 10.2f, 10.8f, 3f, 13f, 5.2f, 5.8f, 12.4f); break;
                case Icon.Copy: Poly(false, 5.5f, 5.5f, 13f, 5.5f, 13f, 13f, 5.5f, 13f); Line(3f, 10.5f, 3f, 3f, 10.5f, 3f); break;
                case Icon.Mirror: Line(8f, 2.5f, 8f, 13.5f); Poly(false, 6f, 5f, 6f, 11f, 2f, 11f); Poly(true, 10f, 5f, 10f, 11f, 14f, 11f); break;
                case Icon.Ping: Line(6.5f, 3.5f, 3.5f, 3.5f, 3.5f, 12.5f, 12.5f, 12.5f, 12.5f, 9.5f); Line(9f, 3f, 13f, 3f, 13f, 7f); Line(13f, 3f, 7.5f, 8.5f); break;
                case Icon.Save: Line(8f, 2.5f, 8f, 9.5f); Line(5f, 6.8f, 8f, 9.8f, 11f, 6.8f); Line(3f, 11f, 3f, 13.2f, 13f, 13.2f, 13f, 11f); break;
                case Icon.Event: Line(2f, 8f, 4f, 8f, 5.5f, 3.5f, 7.8f, 12.5f, 10f, 5.5f, 11.4f, 8f, 14f, 8f); break;
                case Icon.Matrix: for (int y = 0; y < 3; y++) for (int x = 0; x < 3; x++) Box(2.5f + x * 4f, 2.5f + y * 4f, 3f, 3f); break;
                case Icon.Mixer: Line(4f, 2.5f, 4f, 13.5f); Line(8f, 2.5f, 8f, 13.5f); Line(12f, 2.5f, 12f, 13.5f); Box(2.4f, 8.5f, 3.2f, 2.2f); Box(6.4f, 4f, 3.2f, 2.2f); Box(10.4f, 7f, 3.2f, 2.2f); break;
                case Icon.Music: Line(6f, 11.5f, 6f, 3.8f, 12.5f, 2.6f, 12.5f, 10.4f); Circle(4.5f, 11.6f, 1.7f, true); Circle(11f, 10.5f, 1.7f, true); break;
                case Icon.Profiler: Line(2.5f, 2.5f, 2.5f, 13.5f, 13.5f, 13.5f); Line(4.8f, 10.5f, 7.2f, 6.5f, 9.4f, 8.8f, 13f, 3.8f); break;
                case Icon.Sample: for (int i = 0; i < 6; i++) { float h = new[] { 2f, 5f, 3.2f, 5.6f, 3f, 1.4f }[i]; Line(2.8f + i * 2.1f, 8f - h, 2.8f + i * 2.1f, 8f + h); } break;
                case Icon.Random: Line(2.5f, 5f, 5f, 5f, 10.5f, 11f, 13f, 11f); Line(2.5f, 11f, 5f, 11f, 10.5f, 5f, 13f, 5f); Line(11.4f, 3.2f, 13.4f, 5f, 11.4f, 6.8f); Line(11.4f, 9.2f, 13.4f, 11f, 11.4f, 12.8f); break;
                case Icon.Sequence: Box(2.5f, 3f, 3f, 2.2f); Box(6.5f, 6.9f, 3f, 2.2f); Box(10.5f, 10.8f, 3f, 2.2f); break;
                case Icon.Switch: Line(2.5f, 8f, 6f, 8f, 12.5f, 3.8f); Line(8.5f, 9.8f, 12.5f, 12.2f); Circle(6f, 8f, 1.3f, true); break;
                case Icon.Blend: Line(2.5f, 4f, 6f, 4f, 10f, 12f, 13.5f, 12f); Line(2.5f, 12f, 6f, 12f, 10f, 4f, 13.5f, 4f); break;
                case Icon.Timeline: Box(2.5f, 3f, 6f, 2.4f); Box(6f, 6.8f, 6f, 2.4f); Box(9.5f, 10.6f, 4f, 2.4f); break;
                case Icon.ModalSynth: Line(3f, 13f, 3f, 3f); Line(6f, 13f, 6f, 6f); Line(9f, 13f, 9f, 8.4f); Line(12f, 13f, 12f, 10.6f); break;
                case Icon.ContinuousSynth: Wave(5f); Wave(8f); Wave(11f); break;
                case Icon.Metronome: Poly(false, 6f, 2.5f, 10f, 2.5f, 12.5f, 13.5f, 3.5f, 13.5f); Line(8f, 10.5f, 12.2f, 4f); break;
                case Icon.Shuffle: Poly(false, 2.5f, 5.5f, 9f, 5.5f, 9f, 13f, 2.5f, 13f); Line(6f, 3f, 11.5f, 3f, 11.5f, 10.5f); Line(4.6f, 9.2f, 6.9f, 9.2f); Line(13.6f, 5f, 13.6f, 8.5f); break;
                case Icon.Device: Poly(false, 5f, 1.8f, 11f, 1.8f, 11f, 14.2f, 5f, 14.2f); Line(7.2f, 12f, 8.8f, 12f); break;
                case Icon.Link: Arc(5f, 8f, 3f, 60f, 300f); Arc(11f, 8f, 3f, 240f, 480f); Line(5.8f, 8f, 10.2f, 8f); break;
                case Icon.Chevron: Line(4.5f, 6.5f, 8f, 10f, 11.5f, 6.5f); break;
                case Icon.Modulator: Wave(8f); Line(2.5f, 13f, 13.5f, 13f); break;
                case Icon.Parameters: Line(2.5f, 5f, 13.5f, 5f); Line(2.5f, 11f, 13.5f, 11f); Circle(6f, 5f, 1.8f, true); Circle(10.5f, 11f, 1.8f, true); break;
                default: Circle(8f, 8f, 5f, false); break;
            }

            Vector2 P(float x, float y) => origin + new Vector2(x, y) * k;

            void Poly(bool fill, params float[] xy)
            {
                p.BeginPath(); p.MoveTo(P(xy[0], xy[1]));
                for (int i = 2; i < xy.Length; i += 2) p.LineTo(P(xy[i], xy[i + 1]));
                p.ClosePath();
                if (fill) p.Fill(); else p.Stroke();
            }

            void Line(params float[] xy)
            {
                p.BeginPath(); p.MoveTo(P(xy[0], xy[1]));
                for (int i = 2; i < xy.Length; i += 2) p.LineTo(P(xy[i], xy[i + 1]));
                p.Stroke();
            }

            void Box(float x, float y, float w, float h) => Poly(true, x, y, x + w, y, x + w, y + h, x, y + h);
            void Arc(float x, float y, float r, float from, float to) { p.BeginPath(); p.Arc(P(x, y), r * k, from, to); p.Stroke(); }

            void Circle(float x, float y, float r, bool fill)
            {
                p.BeginPath(); p.Arc(P(x, y), r * k, 0f, 360f); p.ClosePath();
                if (fill) p.Fill(); else p.Stroke();
            }

            void Wave(float y)
            {
                p.BeginPath(); p.MoveTo(P(2.5f, y));
                p.BezierCurveTo(P(4.5f, y - 2.6f), P(6f, y - 2.6f), P(8f, y));
                p.BezierCurveTo(P(10f, y + 2.6f), P(11.5f, y + 2.6f), P(13.5f, y));
                p.Stroke();
            }
        }
    }
}
