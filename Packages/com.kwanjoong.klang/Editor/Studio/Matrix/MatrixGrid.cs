#nullable enable
using System;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// 16 strikers x 16 targets. One focusable element: the arrows move the selection, a click or a drag strikes, and
    /// holding S while moving the pointer scrapes.
    /// </summary>
    internal sealed class MatrixGrid : VisualElement
    {
        private const int Size = PreviewMaterial.Count;
        private readonly Cell[] _cells = new Cell[Size * Size];
        private readonly Label[] _rows = new Label[Size], _columns = new Label[Size];
        private int _pointer = -1, _struck = -1, _hover = -1, _selected;
        private bool _scraping;
        private Vector2 _last;
        private double _lastTime;

        public MatrixGrid()
        {
            this.Class("klang-grid");
            focusable = true;
            name = "matrix-grid";
            VisualElement header = new VisualElement().Class("klang-grid__row", "klang-grid__row--header").With(Ui.Text("striker ↓  target →", "klang-grid__head"));
            for (int t = 0; t < Size; t++)
            {
                header.Add(_columns[t] = Ui.Text(PreviewMaterial.ShortNames[t], "klang-grid__column"));
                _columns[t].tooltip = "Target: " + (KlangMaterialKind)t;
            }
            Add(header);
            for (int s = 0; s < Size; s++)
            {
                VisualElement row = new VisualElement().Class("klang-grid__row").With(_rows[s] = Ui.Text(((KlangMaterialKind)s).ToString(), "klang-grid__head"));
                for (int t = 0; t < Size; t++) row.Add(_cells[s * Size + t] = new Cell { name = "cell-" + s + "-" + t });
                Add(row);
            }
            RegisterCallback<PointerDownEvent>(OnDown);
            RegisterCallback<PointerMoveEvent>(OnMove);
            RegisterCallback<PointerUpEvent>(e => { if (e.pointerId == _pointer) { this.ReleasePointer(_pointer); _pointer = -1; } });
            RegisterCallback<PointerCaptureOutEvent>(_ => _pointer = -1);
            RegisterCallback<PointerLeaveEvent>(_ => { Hover(-1); EndScrape(); });
            RegisterCallback<FocusOutEvent>(_ => EndScrape());
            RegisterCallback<KeyDownEvent>(OnKeyDown);
            RegisterCallback<KeyUpEvent>(e => { if (e.keyCode == KeyCode.S) EndScrape(); });
            this.KeepArrowKeys();
        }

        /// <summary>A strike: striker, target, and where in the cell it was (0 left, 1 right).</summary>
        public event Action<int, int, float>? Struck;
        /// <summary>The selection moved without a strike.</summary>
        public event Action<int, int>? Moved;
        /// <summary>Enter: edit the selected cell.</summary>
        public event Action? Edit;
        /// <summary>M: copy the cell to its mirrored pair.</summary>
        public event Action? Mirror;
        public event Action<int, int>? ScrapeStarted;
        /// <summary>Pointer movement while scraping: speed in m/s, and the change of force in N.</summary>
        public event Action<float, float>? Scraped;
        public event Action? ScrapeEnded;

        public void Paint(int striker, int target, float tone, bool authored, string tip)
        {
            Cell cell = _cells[striker * Size + target];
            cell.Tone = tone;
            cell.IsAuthored = authored;
            cell.tooltip = tip;
        }

        public void Select(int striker, int target)
        {
            _cells[_selected].EnableInClassList("klang-on", false);
            _selected = striker * Size + target;
            _cells[_selected].EnableInClassList("klang-on", true);
            Headers();
        }

        private void Hover(int index) { if (_hover == index) return; _hover = index; Headers(); }

        private void Headers()
        {
            int shown = _hover >= 0 ? _hover : _selected;
            for (int i = 0; i < Size; i++) { _rows[i].EnableInClassList("klang-on", i == shown / Size); _columns[i].EnableInClassList("klang-on", i == shown % Size); }
        }

        /// <summary>Works from the layout, so a gap between two cells still belongs to one of them.</summary>
        private int At(Vector2 position, out float x)
        {
            x = 0.5f;
            for (int s = 0; s < Size; s++)
            {
                Rect row = _cells[s * Size].parent.layout;
                if (position.y < row.yMin || position.y >= row.yMax) continue;
                Rect first = _cells[s * Size].layout, last = _cells[s * Size + Size - 1].layout;
                float width = (last.xMax - first.xMin) / Size, at = (position.x - row.xMin - first.xMin) / Mathf.Max(1f, width);
                if (at < 0f || at >= Size) return -1;
                x = at - Mathf.Floor(at);
                return s * Size + (int)at;
            }
            return -1;
        }

        private void OnDown(PointerDownEvent e)
        {
            if (e.button != 0) return;
            Focus();
            int index = At(e.localPosition, out float x);
            if (index < 0) return;
            _pointer = e.pointerId;
            this.CapturePointer(_pointer);
            Hit(index, x);
            e.StopPropagation();
        }

        private void OnMove(PointerMoveEvent e)
        {
            int index = At(e.localPosition, out float x);
            Hover(index);
            Vector2 position = e.localPosition;
            if (_scraping)
            {
                double now = UnityEditor.EditorApplication.timeSinceStartup;
                float dt = Mathf.Max(0.004f, (float)(now - _lastTime));
                Scraped?.Invoke(Mathf.Min(4f, Mathf.Abs(position.x - _last.x) / dt * 0.003f), (_last.y - position.y) * 0.25f);
                _lastTime = now;
            }
            else if (e.pointerId == _pointer && index >= 0 && index != _struck) Hit(index, x);
            _last = position;
        }

        private void Hit(int index, float x)
        {
            _struck = index;
            Select(index / Size, index % Size);
            _cells[index].Flash();
            Struck?.Invoke(index / Size, index % Size, x);
        }

        private void OnKeyDown(KeyDownEvent e)
        {
            if (e.actionKey) return;
            int s = _selected / Size, t = _selected % Size;
            switch (e.keyCode)
            {
                case KeyCode.UpArrow: Move(s - 1, t); break;
                case KeyCode.DownArrow: Move(s + 1, t); break;
                case KeyCode.LeftArrow: Move(s, t - 1); break;
                case KeyCode.RightArrow: Move(s, t + 1); break;
                case KeyCode.Return: case KeyCode.KeypadEnter: Edit?.Invoke(); break;
                case KeyCode.M: Mirror?.Invoke(); break;
                case KeyCode.S:
                    if (_scraping) break;
                    _scraping = true;
                    _lastTime = UnityEditor.EditorApplication.timeSinceStartup;
                    int over = _hover >= 0 ? _hover : _selected;
                    ScrapeStarted?.Invoke(over / Size, over % Size);
                    break;
                default: return;
            }
            e.StopPropagation();
        }

        public void Move(int striker, int target)
        {
            Select(Mathf.Clamp(striker, 0, Size - 1), Mathf.Clamp(target, 0, Size - 1));
            Moved?.Invoke(_selected / Size, _selected % Size);
        }

        private void EndScrape() { if (!_scraping) return; _scraping = false; ScrapeEnded?.Invoke(); }

        private sealed class Cell : StudioCanvas
        {
            private float _tone = -1f;
            private bool _authored, _flash;

            public Cell() { this.Class("klang-cell"); usageHints = UsageHints.None; }

            public float Tone { set { if (_tone == value) return; _tone = value; MarkDirtyRepaint(); } }
            public bool IsAuthored { set { if (_authored == value) return; _authored = value; MarkDirtyRepaint(); } }

            /// <summary>A short blink, so a drag across the grid shows which cells were heard.</summary>
            public void Flash()
            {
                _flash = true;
                MarkDirtyRepaint();
                schedule.Execute(() => { _flash = false; MarkDirtyRepaint(); }).StartingIn(90);
            }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                p.FillRect(area, _flash ? Palette.Text : Palette.Ramp(_tone), 2.5f);
                if (!_authored) return;
                var center = new Vector2(area.xMax - 6f, area.yMin + 6f);
                p.Dot(center, 4.5f, Palette.Well);
                p.Dot(center, 3f, Palette.Text);
            }
        }
    }

    /// <summary>The colour ramp of the grid, dull to bright.</summary>
    internal sealed class ToneLegend : StudioCanvas
    {
        private QuadBatch _quads = QuadBatch.Create(48);
        public ToneLegend() { this.Class("klang-legend"); tooltip = "Estimated spectral centre of the sound: " + Units.Hertz(MatrixTone.DullHz) + " to " + Units.Hertz(MatrixTone.BrightHz); }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            const int steps = 32;
            for (int i = 0; i < steps; i++) _quads.Add(new Rect(area.xMin + area.width * i / steps, area.yMin, area.width / steps + 0.5f, area.height), Palette.Ramp(i / (steps - 1f)));
            _quads.Flush(context);
        }
    }
}
