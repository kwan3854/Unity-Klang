#nullable enable
using System;
using System.Globalization;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>The last 20 seconds of stage times and loudness, with the time of each sample. Nothing is allocated while it runs.</summary>
    internal sealed class LiveHistory
    {
        public const double Seconds = 20.0;
        public const int Stages = LiveData.Stages, Capacity = 1200;

        private readonly double[] _time = new double[Capacity];
        private readonly float[] _stages = new float[Capacity * Stages], _total = new float[Capacity], _momentary = new float[Capacity], _shortTerm = new float[Capacity];
        private int _head;

        public int Count { get; private set; }
        /// <summary>The time at the right edge of a graph.</summary>
        public double Now { get; private set; }

        public void Add(LiveData data, double now)
        {
            float total = 0f;
            for (int i = 0; i < Stages; i++) total += _stages[_head * Stages + i] = data.Stage(i);
            _total[_head] = total;
            _momentary[_head] = data.Telemetry.lufs_momentary;
            _shortTerm[_head] = data.Telemetry.lufs_short_term;
            _time[_head] = Now = now;
            _head = (_head + 1) % Capacity;
            if (Count < Capacity) Count++;
        }

        public void Clear() { Count = _head = 0; }

        // 0 is the oldest sample kept.
        private int Slot(int index) => (_head - Count + index + Capacity) % Capacity;
        public double Time(int index) => _time[Slot(index)];
        public float Stage(int index, int stage) => _stages[Slot(index) * Stages + stage];
        public float Total(int index) => _total[Slot(index)];
        public float Momentary(int index) => _momentary[Slot(index)];
        public float ShortTerm(int index) => _shortTerm[Slot(index)];

        /// <summary>The highest sample in each column, or -1. Columns are fixed in time, so the picture moves but does not flicker.</summary>
        public int Columns(int[] best, int count, out float shift)
        {
            double step = Seconds / count, left = (Now - Seconds) / step, first = Math.Floor(left);
            shift = (float)(left - first);
            for (int i = 0; i <= count; i++) best[i] = -1;
            for (int i = 0; i < Count; i++)
            {
                double at = Math.Floor(Time(i) / step) - first;
                if (at < 0.0 || at > count) continue;
                int column = (int)at;
                if (best[column] < 0 || Total(i) > Total(best[column])) best[column] = i;
            }

            return count + 1;
        }
    }

    /// <summary>
    /// What one block spends its time on: eight stages stacked over the last 20 seconds, against the 0.8 ms budget. The
    /// legend is also the table of values: of the moment under the pointer, or else of the last second.
    /// </summary>
    internal sealed class StageView : VisualElement
    {
        /// <summary>In the order of NativeEngineStats.stage_us.</summary>
        public static readonly (string Name, string Tip)[] Names =
        {
            ("Sources", "Clips, decoders and synths"), ("Filters", "Low-pass, high-pass and occlusion of each voice"), ("Spatial", "HRTF and panning"),
            ("Reflections", "Early reflections of the room"), ("Decode", "Sound field to two ears"), ("Buses", "Effects and sends"),
            ("Master", "Master effects, limiter and meters"), ("Control", "The update once per frame. It runs on the game thread, not in the audio callback"),
        };

        private readonly LiveHistory _history;
        private readonly Graph _graph;
        private readonly Label[] _values = new Label[LiveHistory.Stages];
        private readonly Label _total = Ui.Number("", "klang-stages__value"), _when = Ui.Text("last second", "klang-caption");

        public StageView(LiveHistory history)
        {
            _history = history;
            name = "stage-graph";
            this.Class("klang-stages");
            _graph = new Graph(history, Show);
            VisualElement legend = new VisualElement().Class("klang-stages__legend");
            // Top down like the stack.
            for (int i = Names.Length - 1; i >= 0; i--)
            {
                _values[i] = Ui.Number("", "klang-stages__value");
                legend.Add(new VisualElement { tooltip = Names[i].Tip }.Class("klang-stages__row").With(new VisualElement().Class("klang-stages__key", "klang-stage-" + (i + 1)), Ui.Text(Names[i].Name, "klang-stages__name"), _values[i]));
            }

            legend.Add(new VisualElement { tooltip = "Sum of all stages, µs" }.Class("klang-stages__row", "klang-stages__row--total").With(_when, Ui.Spacer(), _total));
            this.With(_graph, legend);
        }

        /// <summary>True shows the stages as large as they fit, also when that leaves the budget line outside.</summary>
        public bool IsFitted { get => _graph.IsFitted; set { _graph.IsFitted = value; _graph.MarkDirtyRepaint(); } }

        public void Changed() => _graph.MarkDirtyRepaint();

        /// <summary>Text is updated ten times a second: more is unreadable.</summary>
        public void ShowValues() => Show(_graph.Hovered);

        private void Show(int sample)
        {
            if (sample >= 0 && sample < _history.Count)
            {
                for (int i = 0; i < _values.Length; i++) _values[i].Set(Units.Micros(_history.Stage(sample, i)));
                _total.Set(Units.Micros(_history.Total(sample)));
                _when.Set((_history.Now - _history.Time(sample)).ToString("0.0", CultureInfo.InvariantCulture) + " s ago");
                return;
            }

            float all = 0f;
            for (int i = 0; i < _values.Length; i++)
            {
                float sum = 0f;
                int count = 0;
                for (int s = _history.Count - 1; s >= 0 && _history.Now - _history.Time(s) <= 1.0; s--, count++) sum += _history.Stage(s, i);
                float mean = count > 0 ? sum / count : 0f;
                all += mean;
                _values[i].Set(count > 0 ? Units.Micros(mean) : "-");
            }

            _total.Set(_history.Count > 0 ? Units.Micros(all) : "-");
            _when.Set("last second");
        }

        private sealed class Graph : StudioCanvas
        {
            private const int MaxColumns = 480;
            private static readonly CustomStyleProperty<Color>[] Tokens = MakeTokens();
            private readonly LiveHistory _history;
            private readonly Action<int> _show;
            private readonly Color[] _colors = new Color[LiveHistory.Stages];
            private readonly int[] _best = new int[MaxColumns + 1];
            private QuadBatch _quads = QuadBatch.Create((MaxColumns + 1) * LiveHistory.Stages);
            private float _hover = -1f;

            public Graph(LiveHistory history, Action<int> show)
            {
                _history = history;
                _show = show;
                AddToClassList("klang-stages__graph");
                RegisterCallback<PointerMoveEvent>(e => { _hover = e.localPosition.x; MarkDirtyRepaint(); });
                RegisterCallback<PointerLeaveEvent>(_ => { _hover = -1f; Hovered = -1; _show(-1); MarkDirtyRepaint(); });
                RegisterCallback<CustomStyleResolvedEvent>(e => { for (int i = 0; i < Tokens.Length; i++) if (e.customStyle.TryGetValue(Tokens[i], out Color color)) _colors[i] = color; });
            }

            public bool IsFitted { get; set; }
            public int Hovered { get; private set; } = -1;

            private static CustomStyleProperty<Color>[] MakeTokens()
            {
                var tokens = new CustomStyleProperty<Color>[LiveHistory.Stages];
                for (int i = 0; i < tokens.Length; i++) tokens[i] = new CustomStyleProperty<Color>("--draw-stage-" + (i + 1));
                return tokens;
            }

            private float Top()
            {
                float highest = IsFitted ? 1f : StatsHistory.BudgetMicros * 1.2f;
                for (int i = 0; i < _history.Count; i++) highest = Mathf.Max(highest, _history.Total(i) * 1.05f);
                foreach (float step in new[] { 20f, 50f, 100f, 200f, 500f, 1000f, 1500f, 2500f, 5000f, 10000f, 25000f, 100000f }) if (highest <= step) return step;
                return highest;
            }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float top = Top();
                Color quiet = StudioPalette.Fade(Palette.Text, 0.62f);
                area = DrawTimeAxis(context, area, (int)LiveHistory.Seconds, 5);
                p.Line(new Vector2(area.xMin, area.center.y), new Vector2(area.xMax, area.center.y), Palette.Grid);

                int count = Mathf.Clamp((int)(area.width / 2f), 1, MaxColumns), used = _history.Columns(_best, count, out float shift);
                float width = area.width / count;
                for (int c = 0; c < used; c++)
                {
                    int sample = _best[c];
                    if (sample < 0) continue;
                    float x = area.xMin + (c - shift) * width, left = Mathf.Max(area.xMin, x), right = Mathf.Min(area.xMax, x + width), y = area.yMax;
                    for (int i = 0; i < LiveHistory.Stages; i++)
                    {
                        float h = area.height * _history.Stage(sample, i) / top;
                        if (h <= 0f || y <= area.yMin) continue;
                        h = Mathf.Min(h, y - area.yMin);
                        // The background shows between two stages, so neighbours differ by more than their colour.
                        float gap = h > 4f && i > 0 ? 1f : 0f;
                        _quads.Add(new Rect(left, y - h, right - left, h - gap), _colors[i]);
                        y -= h;
                    }
                }

                _quads.Flush(context);
                float budget = area.yMax - area.height * StatsHistory.BudgetMicros / top;
                if (budget >= area.yMin)
                {
                    p.Dashed(new Vector2(area.xMin, budget), new Vector2(area.xMax, budget), Palette.Text, 1.5f, 5f);
                    context.DrawText("budget 0.8 ms", new Vector2(area.xMin + 6f, budget < area.yMin + 16f ? budget + 2f : budget - 15f), 10f, Palette.Text);
                }
                else context.DrawText("budget 0.8 ms is above", new Vector2(area.xMin + 6f, area.yMin + 2f), 10f, Palette.Text);
                string scale = Units.Micros(top) + " µs";
                context.DrawText(scale, new Vector2(area.xMax - scale.Length * 5.4f - 5f, area.yMin + 2f), 9f, quiet);
                if (_hover < 0f) return;
                int column = Mathf.Clamp((int)((_hover - area.xMin) / width + shift), 0, count);
                Hovered = _best[column];
                float at = Mathf.Clamp(area.xMin + (column - shift + 0.5f) * width, area.xMin, area.xMax);
                p.Line(new Vector2(at, area.yMin), new Vector2(at, area.yMax), Palette.Text);
            }
        }
    }

    /// <summary>Loudness of the output: momentary as a thin line, short-term as a thick one, over the last 20 seconds.</summary>
    internal sealed class LoudnessTrace : StudioCanvas
    {
        private const float Low = -48f, High = 0f;
        private readonly LiveHistory _history;

        public LoudnessTrace(LiveHistory history)
        {
            _history = history;
            name = "loudness-graph";
            AddToClassList("klang-loudness__graph");
            tooltip = "The last 20 seconds. Thin: momentary (400 ms). Thick: short-term (3 s). Lines at -36, -24 and -12 LUFS";
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            Painter2D p = context.painter2D;
            for (int db = -36; db < 0; db += 12)
            {
                float y = Y(db);
                p.Line(new Vector2(area.xMin, y), new Vector2(area.xMax, y), Palette.Grid);
                context.DrawText(db.ToString(CultureInfo.InvariantCulture), new Vector2(area.xMin + 3f, y - 11f), 8f, StudioPalette.Fade(Palette.Text, 0.62f));
            }

            Trace(false, StudioPalette.Fade(Palette.Text, 0.55f), 1f);
            Trace(true, Palette.Accent, 2f);

            float Y(float lufs) => area.yMax - 1f - (area.height - 2f) * Mathf.InverseLerp(Low, High, lufs);

            void Trace(bool isShort, Color color, float width)
            {
                p.strokeColor = color; p.lineWidth = width; p.lineJoin = LineJoin.Round;
                p.BeginPath();
                bool down = false;
                float last = float.NegativeInfinity;
                for (int i = 0; i < _history.Count; i++)
                {
                    float x = area.xMax - area.width * (float)((_history.Now - _history.Time(i)) / LiveHistory.Seconds), value = isShort ? _history.ShortTerm(i) : _history.Momentary(i);
                    if (x < area.xMin || x - last < 1f && i < _history.Count - 1) continue;
                    // Silence has no loudness: the line stops instead of running along the bottom.
                    if (!(value > Low)) { down = false; continue; }
                    var point = new Vector2(x, Y(Mathf.Min(High, value)));
                    if (down) p.LineTo(point); else p.MoveTo(point);
                    down = true;
                    last = x;
                }

                p.Stroke();
            }
        }
    }
}
