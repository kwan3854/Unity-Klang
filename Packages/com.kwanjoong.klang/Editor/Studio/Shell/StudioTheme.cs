#nullable enable
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Loads the style sheet and picks the token set. Panels and text use Unity's own theme variables.</summary>
    internal static class StudioTheme
    {
        public const string StylePath = "Packages/com.kwanjoong.klang/Editor/Studio/StudioStyles.uss";
        public const string RootClass = "klang-studio", DarkClass = "klang-dark", LightClass = "klang-light";

        private static Font? s_mono;

        public static void Apply(VisualElement root, bool dark)
        {
            root.AddToClassList(RootClass);
            root.EnableInClassList(DarkClass, dark);
            root.EnableInClassList(LightClass, !dark);
            var sheet = AssetDatabase.LoadAssetAtPath<StyleSheet>(StylePath);
            if (sheet != null && !root.styleSheets.Contains(sheet)) root.styleSheets.Add(sheet);
        }

        /// <summary>Numbers use the Editor's own monospaced font, so they do not jitter while they change.</summary>
        public static T Numeric<T>(this T element) where T : VisualElement
        {
            element.AddToClassList("klang-number");
            s_mono ??= EditorGUIUtility.Load("Fonts/RobotoMono/RobotoMono-Regular.ttf") as Font;
            if (s_mono != null) element.style.unityFontDefinition = new StyleFontDefinition(s_mono);
            return element;
        }
    }

    /// <summary>The theme colours a custom-drawn element needs. Read from the style sheet, never written in code.</summary>
    internal struct StudioPalette
    {
        public Color Accent, Safe, Warm, Hot, Virtual, Text, Faint, Grid, Well, RampLow, RampHigh;

        private static readonly CustomStyleProperty<Color> AccentToken = new CustomStyleProperty<Color>("--draw-accent"), SafeToken = new CustomStyleProperty<Color>("--draw-safe"),
            WarmToken = new CustomStyleProperty<Color>("--draw-warm"), HotToken = new CustomStyleProperty<Color>("--draw-hot"), VirtualToken = new CustomStyleProperty<Color>("--draw-virtual"),
            TextToken = new CustomStyleProperty<Color>("--draw-text"), FaintToken = new CustomStyleProperty<Color>("--draw-faint"), GridToken = new CustomStyleProperty<Color>("--draw-grid"),
            WellToken = new CustomStyleProperty<Color>("--draw-well"), LowToken = new CustomStyleProperty<Color>("--draw-ramp-low"), HighToken = new CustomStyleProperty<Color>("--draw-ramp-high");

        public void Read(ICustomStyle style)
        {
            style.TryGetValue(AccentToken, out Accent); style.TryGetValue(SafeToken, out Safe); style.TryGetValue(WarmToken, out Warm); style.TryGetValue(HotToken, out Hot);
            style.TryGetValue(VirtualToken, out Virtual); style.TryGetValue(TextToken, out Text); style.TryGetValue(FaintToken, out Faint); style.TryGetValue(GridToken, out Grid);
            style.TryGetValue(WellToken, out Well); style.TryGetValue(LowToken, out RampLow); style.TryGetValue(HighToken, out RampHigh);
        }

        /// <summary>One lightness ramp, dull to bright.</summary>
        public readonly Color Ramp(float t) => Color.Lerp(RampLow, RampHigh, Mathf.Clamp01(t));
        /// <summary>Meter colour of a level: below -18 dBFS safe, below -6 warm, above hot.</summary>
        public readonly Color Level(float db) => db < -18f ? Safe : db < -6f ? Warm : Hot;
        public static Color Fade(Color color, float alpha) { color.a *= alpha; return color; }
    }

    /// <summary>Base of every custom-drawn element: resolves the palette and skips drawing without a size.</summary>
    internal abstract class StudioCanvas : VisualElement
    {
        protected StudioPalette Palette;

        protected StudioCanvas()
        {
            AddToClassList("klang-canvas");
            generateVisualContent += context =>
            {
                Rect area = contentRect;
                if (area.width >= 1f && area.height >= 1f) Draw(context, area);
            };
            RegisterCallback<CustomStyleResolvedEvent>(e => { Palette.Read(e.customStyle); MarkDirtyRepaint(); });
        }

        protected abstract void Draw(MeshGenerationContext context, Rect area);

        /// <summary>Lines and labels of a time that ends now. The labels have a strip of their own, so no data hides them.</summary>
        /// <returns>The part of the area that is left for the data.</returns>
        protected Rect DrawTimeAxis(MeshGenerationContext context, Rect area, int seconds, int step)
        {
            const float strip = 14f;
            var plot = new Rect(area.xMin, area.yMin, area.width, area.height - strip);
            Color ink = StudioPalette.Fade(Palette.Text, 0.62f);
            for (int s = 0; s <= seconds; s += step)
            {
                float x = area.xMax - area.width * s / seconds;
                if (s > 0 && s < seconds) context.painter2D.Line(new Vector2(x, plot.yMin), new Vector2(x, plot.yMax), Palette.Grid);
                string text = s == 0 ? "now" : s == seconds ? s + " s ago" : s.ToString(System.Globalization.CultureInfo.InvariantCulture);
                float wide = text.Length * 5f;
                context.DrawText(text, new Vector2(Mathf.Clamp(x - wide * 0.5f, area.xMin + 4f, area.xMax - wide - 4f), plot.yMax + 1f), 9f, ink);
            }

            context.painter2D.Line(new Vector2(plot.xMin, plot.yMax), new Vector2(plot.xMax, plot.yMax), Palette.Grid);
            return plot;
        }
    }

    /// <summary>Collects flat rectangles and draws them as one mesh: cheap enough for meters at 60 Hz.</summary>
    internal struct QuadBatch
    {
        private Vertex[] _vertices;
        private ushort[] _indices;
        private int _count;

        public static QuadBatch Create(int capacity) => new QuadBatch { _vertices = new Vertex[capacity * 4], _indices = new ushort[capacity * 6] };

        public void Add(Rect r, Color color)
        {
            if (r.width <= 0f || r.height <= 0f || _count * 4 + 4 > _vertices.Length) return;
            int v = _count * 4, i = _count * 6;
            Color32 tint = color;
            _vertices[v] = new Vertex { position = new Vector3(r.xMin, r.yMin, Vertex.nearZ), tint = tint };
            _vertices[v + 1] = new Vertex { position = new Vector3(r.xMax, r.yMin, Vertex.nearZ), tint = tint };
            _vertices[v + 2] = new Vertex { position = new Vector3(r.xMax, r.yMax, Vertex.nearZ), tint = tint };
            _vertices[v + 3] = new Vertex { position = new Vector3(r.xMin, r.yMax, Vertex.nearZ), tint = tint };
            _indices[i] = (ushort)v; _indices[i + 1] = (ushort)(v + 1); _indices[i + 2] = (ushort)(v + 2);
            _indices[i + 3] = (ushort)v; _indices[i + 4] = (ushort)(v + 2); _indices[i + 5] = (ushort)(v + 3);
            _count++;
        }

        public void Flush(MeshGenerationContext context)
        {
            if (_count > 0)
            {
                MeshWriteData mesh = context.Allocate(_count * 4, _count * 6);
                for (int v = 0; v < _count * 4; v++) mesh.SetNextVertex(_vertices[v]);
                for (int i = 0; i < _count * 6; i++) mesh.SetNextIndex(_indices[i]);
            }
            _count = 0;
        }
    }

    internal static class PainterExtensions
    {
        public static void Line(this Painter2D p, Vector2 from, Vector2 to, Color color, float width = 1f)
        {
            p.strokeColor = color; p.lineWidth = width;
            p.BeginPath(); p.MoveTo(from); p.LineTo(to); p.Stroke();
        }

        public static void Dashed(this Painter2D p, Vector2 from, Vector2 to, Color color, float width = 1f, float dash = 4f)
        {
            float length = Vector2.Distance(from, to);
            Vector2 step = length > 0f ? (to - from) / length : Vector2.zero;
            p.strokeColor = color; p.lineWidth = width;
            p.BeginPath();
            for (float at = 0f; at < length; at += dash * 2f) { p.MoveTo(from + step * at); p.LineTo(from + step * Mathf.Min(length, at + dash)); }
            p.Stroke();
        }

        public static void FillRect(this Painter2D p, Rect r, Color color, float radius = 0f)
        {
            if (r.width <= 0f || r.height <= 0f) return;
            p.fillColor = color;
            p.BeginPath();
            float c = Mathf.Min(radius, Mathf.Min(r.width, r.height) * 0.5f);
            if (c < 0.5f) { p.MoveTo(r.min); p.LineTo(new Vector2(r.xMax, r.yMin)); p.LineTo(r.max); p.LineTo(new Vector2(r.xMin, r.yMax)); }
            else
            {
                p.MoveTo(new Vector2(r.xMin + c, r.yMin));
                p.ArcTo(new Vector2(r.xMax, r.yMin), new Vector2(r.xMax, r.yMax), c);
                p.ArcTo(new Vector2(r.xMax, r.yMax), new Vector2(r.xMin, r.yMax), c);
                p.ArcTo(new Vector2(r.xMin, r.yMax), new Vector2(r.xMin, r.yMin), c);
                p.ArcTo(new Vector2(r.xMin, r.yMin), new Vector2(r.xMax, r.yMin), c);
            }
            p.ClosePath();
            p.Fill();
        }

        public static void Dot(this Painter2D p, Vector2 center, float radius, Color fill)
        {
            p.fillColor = fill;
            p.BeginPath(); p.Arc(center, radius, 0f, 360f); p.ClosePath(); p.Fill();
        }

        public static void Ring(this Painter2D p, Vector2 center, float radius, Color color, float width = 1.5f)
        {
            p.strokeColor = color; p.lineWidth = width;
            p.BeginPath(); p.Arc(center, radius, 0f, 360f); p.ClosePath(); p.Stroke();
        }
    }
}
