#nullable enable
using System;
using System.Globalization;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Block time over the last minute against the budget. Each column shows its worst block, so a spike is never averaged away.</summary>
    internal sealed class CpuGraph : StudioCanvas
    {
        private readonly StatsHistory _history;
        private QuadBatch _quads = QuadBatch.Create(1400);
        private float _hover = -1f;

        public CpuGraph(StatsHistory history)
        {
            _history = history;
            name = "cpu-graph";
            AddToClassList("klang-cpu-graph");
            RegisterCallback<PointerMoveEvent>(e => { _hover = e.localPosition.x; MarkDirtyRepaint(); });
            RegisterCallback<PointerLeaveEvent>(_ => { _hover = -1f; MarkDirtyRepaint(); });
        }

        /// <summary>The scale always holds the budget line. It grows in steps, so the picture does not breathe.</summary>
        private float Top()
        {
            float highest = StatsHistory.BudgetMicros * 1.25f;
            for (int i = 0; i < _history.Count; i++) highest = Mathf.Max(highest, _history.At(i));
            foreach (float step in new[] { 1000f, 1500f, 2500f, 5000f, 10000f, 25000f, 100000f }) if (highest <= step) return step;
            return highest;
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            float top = Top(), budget = area.yMax - area.height * StatsHistory.BudgetMicros / top;
            Painter2D p = context.painter2D;
            for (int s = 10; s < 60; s += 10) p.Line(new Vector2(area.xMax - area.width * s / 60f, area.yMin), new Vector2(area.xMax - area.width * s / 60f, area.yMax), Palette.Grid);

            int columns = Mathf.Min(660, (int)area.width);
            float width = area.width / columns;
            for (int c = 0; c < columns; c++)
            {
                float worst = Worst(c, columns);
                if (worst <= 0f) continue;
                float h = Mathf.Max(1f, area.height * Mathf.Min(1f, worst / top)), x = area.xMin + c * width;
                bool over = worst > StatsHistory.BudgetMicros;
                _quads.Add(new Rect(x, area.yMax - h, width, h), StudioPalette.Fade(over ? Palette.Hot : Palette.Accent, 0.45f));
                _quads.Add(new Rect(x, area.yMax - h, width, 2f), over ? Palette.Hot : Palette.Accent);
            }
            _quads.Flush(context);

            p.Dashed(new Vector2(area.xMin, budget), new Vector2(area.xMax, budget), Palette.Hot, 1.2f);
            context.DrawText("budget 800 µs", new Vector2(area.xMin + 6f, budget - 15f), 10f, Palette.Text);
            context.DrawText("60 s ago", new Vector2(area.xMin + 6f, area.yMax - 14f), 9f, StudioPalette.Fade(Palette.Text, 0.62f));
            context.DrawText("now", new Vector2(area.xMax - 24f, area.yMin + 2f), 9f, StudioPalette.Fade(Palette.Text, 0.62f));

            if (_hover < 0f) return;
            int column = Mathf.Clamp((int)((_hover - area.xMin) / width), 0, columns - 1);
            float at = area.xMin + (column + 0.5f) * width, value = Worst(column, columns);
            p.Line(new Vector2(at, area.yMin), new Vector2(at, area.yMax), Palette.Text);
            string text = value > 0f ? value.ToString("0", CultureInfo.InvariantCulture) + " µs, " + (60f * (1f - column / (float)columns)).ToString("0", CultureInfo.InvariantCulture) + " s ago" : "no data";
            float box = text.Length * 6.2f + 10f, left = Mathf.Clamp(at + 6f, area.xMin, area.xMax - box);
            p.FillRect(new Rect(left, area.yMin + 16f, box, 18f), Palette.Well, 3f);
            context.DrawText(text, new Vector2(left + 5f, area.yMin + 18f), 11f, Palette.Text);
        }

        private float Worst(int column, int columns)
        {
            // The right edge is now; the left stays empty until a minute has passed.
            int first = (int)((long)column * StatsHistory.Capacity / columns) - (StatsHistory.Capacity - _history.Count), last = (int)((long)(column + 1) * StatsHistory.Capacity / columns) - (StatsHistory.Capacity - _history.Count);
            float worst = 0f;
            for (int i = Mathf.Max(0, first); i < last && i < _history.Count; i++) worst = Mathf.Max(worst, _history.At(i));
            return worst;
        }
    }

    /// <summary>Real voices solid, virtual voices hollow, on one scale.</summary>
    internal sealed class VoiceBar : StudioCanvas
    {
        private int _real, _virtual, _scale = 64;
        public VoiceBar() { AddToClassList("klang-voice-bar"); tooltip = "Solid: voices that are rendered. Hollow: voices that only keep their position in time"; }

        public void Show(int real, int virtualVoices)
        {
            if (_real == real && _virtual == virtualVoices) return;
            _real = real; _virtual = virtualVoices;
            while (_scale < real + virtualVoices) _scale *= 2;
            MarkDirtyRepaint();
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            Painter2D p = context.painter2D;
            float real = area.width * _real / _scale, hollow = area.width * _virtual / _scale;
            p.FillRect(new Rect(area.xMin, area.yMin, real, area.height), Palette.Accent, 2f);
            if (hollow < 1f) return;
            var r = new Rect(area.xMin + real + 1.5f, area.yMin + 1f, Mathf.Max(2f, hollow - 2f), area.height - 2f);
            p.strokeColor = Palette.Virtual; p.lineWidth = 1f;
            p.BeginPath();
            for (float x = r.xMin; x < r.xMax; x += 5f) { p.MoveTo(new Vector2(x, r.yMax)); p.LineTo(new Vector2(Mathf.Min(r.xMax, x + 5f), r.yMin)); }
            p.MoveTo(r.min); p.LineTo(new Vector2(r.xMax, r.yMin)); p.LineTo(r.max); p.LineTo(new Vector2(r.xMin, r.yMax)); p.ClosePath();
            p.Stroke();
        }
    }
}
