#nullable enable
using System;
using System.Globalization;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Pointer and keyboard behaviour shared by every slider, fader and handle: Shift for small steps, double-click to
    /// reset, arrows when focused, and one Undo step per drag.
    /// </summary>
    internal abstract class DragControl : VisualElement
    {
        private int _pointer = -1, _undoGroup;
        private Vector2 _last;

        protected DragControl()
        {
            focusable = true;
            RegisterCallback<PointerDownEvent>(OnDown);
            RegisterCallback<PointerMoveEvent>(OnMove);
            RegisterCallback<PointerUpEvent>(e => End(e.pointerId));
            RegisterCallback<PointerCaptureOutEvent>(_ => _pointer = -1);
            RegisterCallback<KeyDownEvent>(OnKey);
            this.KeepArrowKeys();
        }

        public bool IsDragging => _pointer >= 0;
        protected virtual VisualElement DragArea => this;

        /// <summary>Jump to a position when the drag starts. Return false to start a relative drag instead.</summary>
        protected abstract bool Press(Vector2 local);
        /// <summary>Relative movement in pixels; <paramref name="fine"/> is true with Shift.</summary>
        protected abstract void Drag(Vector2 delta, Vector2 local, bool fine);
        protected abstract void Reset();
        /// <summary>Arrow keys: +1 or -1.</summary>
        protected abstract void Nudge(Vector2Int direction, bool fine);
        protected virtual void Confirm() { }

        private void OnDown(PointerDownEvent e)
        {
            if (e.button != 0 || !enabledInHierarchy) return;
            Focus();
            if (e.clickCount == 2) { Reset(); e.StopPropagation(); return; }
            _pointer = e.pointerId;
            _last = e.position;
            Undo.IncrementCurrentGroup();
            _undoGroup = Undo.GetCurrentGroup();
            this.CapturePointer(_pointer);
            AddToClassList("klang-dragging");
            if (!e.shiftKey) Press(this.ChangeCoordinatesTo(DragArea, e.localPosition));
            e.StopPropagation();
        }

        private void OnMove(PointerMoveEvent e)
        {
            if (e.pointerId != _pointer) return;
            Vector2 position = e.position, delta = position - _last;
            _last = position;
            Drag(e.shiftKey ? delta * 0.1f : delta, this.ChangeCoordinatesTo(DragArea, e.localPosition), e.shiftKey);
            e.StopPropagation();
        }

        private void End(int pointerId)
        {
            if (pointerId != _pointer) return;
            _pointer = -1;
            this.ReleasePointer(pointerId);
            RemoveFromClassList("klang-dragging");
            Undo.CollapseUndoOperations(_undoGroup);
        }

        private void OnKey(KeyDownEvent e)
        {
            Vector2Int direction = e.keyCode switch
            {
                KeyCode.LeftArrow => Vector2Int.left, KeyCode.RightArrow => Vector2Int.right, KeyCode.UpArrow => Vector2Int.up, KeyCode.DownArrow => Vector2Int.down,
                _ => Vector2Int.zero,
            };
            if (direction != Vector2Int.zero && !e.actionKey) Nudge(direction, e.shiftKey);
            else if (e.keyCode == KeyCode.Return || e.keyCode == KeyCode.KeypadEnter) Confirm();
            else if (e.keyCode == KeyCode.Backspace || e.keyCode == KeyCode.Delete) Reset();
            else return;
            e.StopPropagation();
        }
    }

    /// <summary>
    /// A number with a bar: label, track, value. Drag or use the arrows, double-click to reset, Enter to type.
    /// The compact form puts the value into the bar and fits a table cell.
    /// </summary>
    internal sealed class ValueBar : DragControl
    {
        private readonly Track _track;
        private readonly Label _value;
        private readonly Func<float, string> _format;
        private readonly bool _compact;
        private TextField? _editor;
        private float _current;
        private bool _auto;

        /// <param name="origin">Where the filled part starts: 0 for a gain, the minimum for a level.</param>
        public ValueBar(string label, float min, float max, float defaultValue, Func<float, string> format, float? origin = null, bool compact = false, bool logarithmic = false)
        {
            Min = TypedMin = min; Max = TypedMax = max; Default = defaultValue; Logarithmic = logarithmic; Origin = origin ?? min;
            _current = defaultValue; _format = format; _compact = compact;
            AddToClassList("klang-value");
            EnableInClassList("klang-value--compact", compact);
            if (label.Length > 0)
            {
                Caption = new Label(label) { pickingMode = PickingMode.Ignore };
                Caption.AddToClassList("klang-value__label");
                Add(Caption);
            }
            _track = new Track(this);
            Add(_track);
            _value = new Label { pickingMode = PickingMode.Ignore }.Numeric();
            _value.AddToClassList("klang-value__number");
            (compact ? (VisualElement)_track : this).Add(_value);
            Show();
        }

        public Label? Caption { get; }
        public float Min { get; }
        public float Max { get; }
        /// <summary>The bar covers the usual range; a typed value may go further, up to these limits.</summary>
        public float TypedMin { get; set; }
        public float TypedMax { get; set; }
        public float Default { get; }
        public float Origin { get; }
        public bool Logarithmic { get; }
        /// <summary>Text to show while the value is not set. Resetting returns to it.</summary>
        public string? AutoText { get; set; }
        public bool IsAuto { get => _auto; set { _auto = value; Show(); } }
        /// <summary>A second mark on the track, for example the live value of a parameter. NaN hides it.</summary>
        public float Marker { get => _track.Marker; set { if (_track.Marker.Equals(value)) return; _track.Marker = value; _track.MarkDirtyRepaint(); } }

        /// <summary>The user changed the value.</summary>
        public event Action<float>? Changed;
        /// <summary>The user returned to "not set".</summary>
        public event Action? Cleared;

        public float Value { get => _current; set { float v = Mathf.Clamp(value, TypedMin, TypedMax); if (v == _current && !_auto) return; _current = v; _auto = false; Show(); Changed?.Invoke(v); } }

        public void SetWithoutNotify(float value)
        {
            value = float.IsNaN(value) ? Default : value;
            if (value == _current && !_auto) return;
            _current = value; _auto = false;
            Show();
        }

        private void Show()
        {
            _value.text = _auto && AutoText != null ? AutoText : _format(_current);
            _value.EnableInClassList("klang-dim", _auto);
            _track.MarkDirtyRepaint();
        }

        public float ToUnit(float value)
        {
            if (Logarithmic) return Mathf.Clamp01(Mathf.Log(Mathf.Max(Min, value) / Min) / Mathf.Log(Max / Min));
            return Mathf.Clamp01((value - Min) / (Max - Min));
        }

        private float FromUnit(float t) => Logarithmic ? Min * Mathf.Pow(Max / Min, Mathf.Clamp01(t)) : Mathf.Lerp(Min, Max, t);

        protected override VisualElement DragArea => _track;

        protected override bool Press(Vector2 local)
        {
            // A compact bar sits in a dense table: a click must not change it, only a drag.
            if (_compact) return false;
            Value = FromUnit(local.x / Mathf.Max(1f, _track.layout.width));
            return true;
        }

        protected override void Drag(Vector2 delta, Vector2 local, bool fine)
        {
            float width = Mathf.Max(_compact ? 160f : 1f, _track.layout.width);
            if (fine || _compact) Value = FromUnit(ToUnit(_current) + delta.x / width); else Value = FromUnit(local.x / width);
        }

        protected override void Reset()
        {
            if (AutoText == null) { Value = Default; return; }
            _current = Default; IsAuto = true;
            Cleared?.Invoke();
        }

        protected override void Nudge(Vector2Int direction, bool fine) => Value = FromUnit(ToUnit(_current) + (direction.x + direction.y) * (fine ? 0.002f : 0.02f));

        protected override void Confirm()
        {
            if (_editor != null) return;
            _editor = new TextField { value = _current.ToString("0.###", CultureInfo.InvariantCulture), selectAllOnFocus = true };
            _editor.AddToClassList("klang-value__editor");
            _editor.RegisterCallback<KeyDownEvent>(e =>
            {
                if (e.keyCode == KeyCode.Return || e.keyCode == KeyCode.KeypadEnter) Close(true); else if (e.keyCode == KeyCode.Escape) Close(false);
                e.StopPropagation();
            }, TrickleDown.TrickleDown);
            _editor.RegisterCallback<FocusOutEvent>(_ => Close(true));
            Add(_editor);
            _editor.Focus();
        }

        private void Close(bool keep)
        {
            if (!(_editor is { } editor)) return;
            _editor = null;
            if (keep && float.TryParse(editor.value, NumberStyles.Float, CultureInfo.InvariantCulture, out float typed)) Value = typed;
            editor.RemoveFromHierarchy();
            Focus();
        }

        private sealed class Track : StudioCanvas
        {
            private readonly ValueBar _owner;
            public float Marker = float.NaN;

            public Track(ValueBar owner)
            {
                _owner = owner;
                pickingMode = PickingMode.Ignore;
                AddToClassList("klang-value__track");
            }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float value = _owner.ToUnit(_owner._current), origin = _owner.ToUnit(_owner.Origin);
                Color accent = _owner.enabledInHierarchy && !_owner._auto ? Palette.Accent : Palette.Virtual;
                if (_owner._compact)
                {
                    // The mark sits under the number, never through it.
                    p.FillRect(area, Palette.Well, 3f);
                    p.FillRect(Span(area, origin, value, area.yMin, area.height), StudioPalette.Fade(accent, 0.26f), 2f);
                    if (_owner._auto) return;
                    p.FillRect(Span(area, origin, value, area.yMax - 2f, 2f), accent);
                    p.FillRect(new Rect(Mathf.Clamp(area.xMin + area.width * value - 1f, area.xMin, area.xMax - 2f), area.yMax - 5f, 2f, 5f), accent);
                    return;
                }
                float y = area.center.y, radius = 5f;
                Rect rail = new Rect(area.xMin, y - 2f, area.width, 4f);
                p.FillRect(rail, Palette.Grid, 2f);
                if (origin > 0.001f && origin < 0.999f) p.FillRect(new Rect(area.xMin + area.width * origin - 0.5f, y - 5f, 1f, 10f), Palette.Faint);
                if (!_owner._auto) p.FillRect(Span(rail, origin, value, rail.yMin, rail.height), accent, 2f);
                if (!float.IsNaN(Marker)) p.FillRect(new Rect(area.xMin + area.width * _owner.ToUnit(Marker) - 1f, y - 6f, 2f, 12f), Palette.Text);
                float x = Mathf.Clamp(area.xMin + area.width * value, area.xMin + radius, area.xMax - radius);
                p.Dot(new Vector2(x, y), radius + 1.5f, Palette.Well);
                p.Dot(new Vector2(x, y), radius, accent);
            }

            private static Rect Span(Rect area, float a, float b, float y, float height)
                => new Rect(area.xMin + area.width * Mathf.Min(a, b), y, area.width * Mathf.Abs(b - a), height);
        }
    }
}
