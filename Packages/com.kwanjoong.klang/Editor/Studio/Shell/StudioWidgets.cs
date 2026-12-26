#nullable enable
using System;
using System.Globalization;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>A button with an icon, a text or both. As a toggle it carries its state in a class, not in colour alone.</summary>
    internal sealed class StudioButton : Button
    {
        private readonly StudioIcon? _icon;
        private readonly Label? _label;

        public StudioButton(Icon? glyph, string text, string tooltip, Action action, params string[] styles) : base(action)
        {
            this.tooltip = tooltip;
            ClearClassList();
            AddToClassList("klang-button");
            foreach (string style in styles) AddToClassList(style);
            if (glyph is { } icon) Add(_icon = new StudioIcon(icon));
            if (text.Length > 0)
            {
                Add(_label = new Label(text) { pickingMode = PickingMode.Ignore });
                _label.AddToClassList("klang-button__text");
                _label.EnableInClassList("klang-button__text--after", glyph != null);
            }
            EnableInClassList("klang-button--icon", glyph != null && text.Length == 0);
        }

        public string Text { get => _label?.text ?? ""; set { if (_label != null && _label.text != value) _label.text = value; } }
        public Icon Shape { set { if (_icon != null) _icon.Shape = value; } }
        public bool IsOn { get => ClassListContains("klang-on"); set => EnableInClassList("klang-on", value); }

        /// <summary>What a click does, without a pointer: for shortcuts and tests.</summary>
        public void Press()
        {
            if (!enabledInHierarchy) return;
            using NavigationSubmitEvent submit = NavigationSubmitEvent.GetPooled();
            submit.target = this;
            SendEvent(submit);
        }
    }

    internal static class Ui
    {
        public static T Class<T>(this T element, params string[] names) where T : VisualElement
        {
            foreach (string name in names) element.AddToClassList(name);
            return element;
        }

        public static T With<T>(this T element, params VisualElement?[] children) where T : VisualElement
        {
            foreach (VisualElement? child in children) if (child != null) element.Add(child);
            return element;
        }

        public static VisualElement Row(params VisualElement?[] children) => new VisualElement().Class("klang-row").With(children);
        public static VisualElement Column(params VisualElement?[] children) => new VisualElement().Class("klang-column").With(children);
        public static VisualElement Spacer() => new VisualElement { pickingMode = PickingMode.Ignore }.Class("klang-spacer");
        public static Label Text(string text, params string[] classes) => new Label(text).Class(classes);
        public static Label Number(string text = "", params string[] classes) => new Label(text).Numeric().Class(classes);

        /// <summary>A titled panel. Extra elements go to the right end of its header.</summary>
        public static VisualElement Panel(string title, out VisualElement body, params VisualElement?[] header)
        {
            body = new VisualElement().Class("klang-panel__body");
            return new VisualElement().Class("klang-panel").With(new VisualElement().Class("klang-panel__header").With(Text(title, "klang-panel__title"), Spacer()).With(header), body);
        }

        /// <summary>What to show when there is nothing yet: it always says what to do next.</summary>
        public static VisualElement Empty(Icon glyph, string title, string hint, params VisualElement?[] actions)
            => new VisualElement().Class("klang-empty").With(new StudioIcon(glyph).Class("klang-empty__icon"), Text(title, "klang-empty__title"), Text(hint, "klang-empty__hint"), Row(actions).Class("klang-empty__actions"));

        /// <summary>A small figure with its caption underneath.</summary>
        public static Label Stat(VisualElement parent, string caption, string tooltip = "")
        {
            Label value = Number("0", "klang-stat__value");
            parent.Add(new VisualElement { tooltip = tooltip }.Class("klang-stat").With(value, Text(caption, "klang-stat__caption")));
            return value;
        }

        /// <summary>The arrow keys change a value or a selection here, so they must not also move the focus away.</summary>
        public static void KeepArrowKeys(this VisualElement element) => element.RegisterCallback<NavigationMoveEvent>(e =>
        {
            if (e.direction == NavigationMoveEvent.Direction.Next || e.direction == NavigationMoveEvent.Direction.Previous) return;
            element.focusController?.IgnoreEvent(e);
            e.StopPropagation();
        });

        /// <summary>Sets a label only when it changed, so an idle window does not lay out text again.</summary>
        public static void Set(this Label label, string text) { if (!string.Equals(label.text, text, StringComparison.Ordinal)) label.text = text; }

        public static void Show(this VisualElement element, bool visible) => element.EnableInClassList("klang-hidden", !visible);
        public static bool IsShown(this VisualElement element) => !element.ClassListContains("klang-hidden");
    }

    internal static class Units
    {
        private static readonly CultureInfo C = CultureInfo.InvariantCulture;
        public static string Plain(float v) => v.ToString("0.00", C);
        public static string Percent(float v) => (v * 100f).ToString("0", C) + " %";
        public static string Decibels(float v) => v <= -79.95f ? "off" : v.ToString("+0.0;-0.0;0.0", C) + " dB";
        public static string Semitones(float v) => v.ToString("+0.0;-0.0;0.0", C) + " st";
        public static string Seconds(float v) => v < 0.9995f ? (v * 1000f).ToString("0", C) + " ms" : v.ToString("0.00", C) + " s";
        public static string Milliseconds(float v) => v.ToString(v < 100f ? "0.0" : "0", C) + " ms";
        public static string Speed(float v) => v.ToString("0.0", C) + " m/s";
        public static string Mass(float v) => v.ToString(v < 10f ? "0.00" : "0.0", C) + " kg";
        public static string Area(float v) => v.ToString("0", C) + " m²";
        public static string Factor(float v) => v.ToString("0.00", C) + " x";
        public static string Hertz(float v) => v < 1000f ? v.ToString("0", C) + " Hz" : (v / 1000f).ToString(v < 10000f ? "0.00" : "0.0", C) + " kHz";
        public static string Micros(float v) => v.ToString(v < 10f ? "0.0" : "0", C);
        public static string Bytes(long v) => v < 1024 ? v + " B" : v < 1 << 20 ? (v / 1024f).ToString("0.0", C) + " KB" : (v / 1048576f).ToString("0.0", C) + " MB";
    }
}
