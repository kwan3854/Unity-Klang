#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The selected cell: what it sounds like now, its modal preset, its clip layers and its tuning. A cell nobody has
    /// authored shows what it falls back to, and one button turns that into an editable cell.
    /// </summary>
    internal sealed class CellInspector : ScrollView
    {
        private readonly Label _title = Ui.Text("", "klang-heading", "klang-ellipsis"), _state = Ui.Text("", "klang-dim", "klang-wrap"), _result = Ui.Number();
        private readonly StudioButton _author, _reset, _mirror, _paste;
        private readonly RenderScope _scope = new RenderScope("This cell at the speed, mass and wetness above, rendered by the preview");
        private readonly ModeView _modes = new ModeView();
        private readonly VisualElement _details = new VisualElement();
        private readonly Action _changed;
        private SerializedObject? _serialized;
        private KlangMaterialMatrixSO? _matrix;
        private MatrixKey _key;

        public CellInspector(VisualElement strike, Action play, Action author, Action reset, Action mirror, Action copy, Action paste, Action changed)
        {
            _changed = changed;
            this.Class("klang-matrix__side");
            _author = new StudioButton(Icon.Pencil, "Author this cell", "Store this cell in the matrix, starting from what you hear now (Enter)", author, "klang-button--primary") { name = "author" };
            _reset = new StudioButton(Icon.Remove, "", "Forget this cell and go back to the default", reset) { name = "reset" };
            _mirror = new StudioButton(Icon.Mirror, "", "Copy to the pair with striker and target swapped (M)", mirror) { name = "mirror" };
            _paste = new StudioButton(null, "Paste", "Paste a copied cell here (Ctrl/Cmd+V)", paste) { name = "paste" };

            VisualElement head = new VisualElement { style = { paddingLeft = 10, paddingRight = 8, paddingTop = 8, paddingBottom = 2 } }.With(
                Ui.Row(_title, Ui.Spacer(), new StudioButton(Icon.Play, "Strike", "Play this cell (Space)", play)), _state,
                new VisualElement { style = { marginTop = 6, marginLeft = -2 } }.Class("klang-row").With(_author, new StudioButton(Icon.Copy, "", "Copy this cell (Ctrl/Cmd+C)", copy), _paste, _mirror, _reset));

            VisualElement sound = Ui.Panel("Strike", out VisualElement body, _result);
            _scope.style.flexGrow = 0; _scope.style.flexBasis = StyleKeyword.Auto; _scope.style.height = 46; _scope.style.marginTop = 4;
            body.With(strike, _scope);

            VisualElement preset = Ui.Panel("Modal preset", out VisualElement modes, new StudioButton(null, "Take from", "Replace the modes with the built-in modes of a material", ShowPresets, "klang-button--quiet") { name = "take-modes" });
            modes.With(_modes, _modeRows);
            this.With(head, sound, preset, _details);
        }

        private readonly VisualElement _modeRows = new VisualElement();

        public void Show(KlangMaterialMatrixSO? matrix, in MatrixKey key)
        {
            _matrix = matrix;
            _key = key;
            KlangMaterialMatrixSO.Cell? cell = MatrixEdit.Find(matrix, key), heard = PreviewEngine.Resolve(matrix, key.Striker, key.Target, key.Modifier);
            bool authored = cell != null;
            _title.text = key.Title;
            _state.text = authored ? key.Modifier + ", authored: " + Summary(cell!)
                : heard != null ? "Not authored for " + key.Modifier + ". Plays the Dry cell with a procedural " + key.Modifier.ToString().ToLowerInvariant() + " layer."
                : "Not authored. Plays the built-in " + key.Target + " modes" + (key.Modifier == KlangSurfaceModifier.Dry ? "." : " with a procedural " + key.Modifier.ToString().ToLowerInvariant() + " layer.");
            _author.Show(!authored);
            _author.SetEnabled(matrix != null);
            _reset.Show(authored);
            _mirror.Show(authored);
            _mirror.SetEnabled(key.Striker != key.Target);
            _paste.SetEnabled(matrix != null && MatrixEdit.HasCopy);
            ShowModes(heard);
            ShowDetails(authored);
        }

        public void ShowRender(PreviewRender render) { _scope.Peaks = render.Peaks; _result.Set(render.Summary); }

        private static string Summary(KlangMaterialMatrixSO.Cell cell)
        {
            int clips = MatrixEdit.ClipCount(cell);
            return clips + (clips == 1 ? " clip + " : " clips + ") + (cell.modes.Count > 0 ? cell.modes.Count + " modes" : "8 built-in modes");
        }

        private string Path => "cells.Array.data[" + MatrixEdit.IndexOf(_matrix, _key) + "]";

        // ---- modes ----

        private void ShowModes(KlangMaterialMatrixSO.Cell? heard)
        {
            _modes.Show(PreviewMaterial.ModesOrDefault(heard?.modes, _key.Target), heard?.sizeScale ?? 1f);
            _modeRows.Clear();
            KlangMaterialMatrixSO.Cell? cell = MatrixEdit.Find(_matrix, _key);
            if (cell == null) return;
            if (cell.modes.Count == 0) { _modeRows.Add(new StudioButton(Icon.Copy, "Copy built-in modes to edit them", "Start from the eight modes of " + _key.Target, () => TakeModes(_key.Target))); return; }

            _modeRows.Add(new VisualElement().Class("klang-mode-row", "klang-caption").With(Ui.Text(""), Head("Frequency"), Head("Gain"), Head("Ring time"), Head("", 20f)));
            for (int i = 0; i < cell.modes.Count; i++)
            {
                int index = i;
                KlangModalSynthNode.Mode mode = cell.modes[i];
                ValueBar hz = new ValueBar("", 30f, 16000f, mode.frequencyHz, Units.Hertz, compact: true, logarithmic: true), gain = new ValueBar("", 0f, 1f, mode.relativeGain, Units.Plain, compact: true),
                    t60 = new ValueBar("", 0.005f, 8f, mode.t60Seconds, Units.Seconds, compact: true, logarithmic: true);
                hz.Changed += v => Set("modes.Array.data[" + index + "].frequencyHz", v);
                gain.Changed += v => Set("modes.Array.data[" + index + "].relativeGain", v);
                t60.Changed += v => Set("modes.Array.data[" + index + "].t60Seconds", v);
                _modeRows.Add(new VisualElement().Class("klang-mode-row").With(Ui.Text((i + 1).ToString(), "klang-dim"), hz, gain, t60,
                    new StudioButton(Icon.Remove, "", "Remove this mode", () => EditModes("Remove Mode", c => c.modes.RemoveAt(index)), "klang-button--quiet").Class("klang-button--small")));
            }
            if (cell.modes.Count < MatrixEdit.MaxModes)
                _modeRows.Add(new StudioButton(Icon.Plus, "Mode", "Add a mode above the highest one", () => EditModes("Add Mode", static c =>
                {
                    KlangModalSynthNode.Mode top = c.modes[c.modes.Count - 1];
                    c.modes.Add(new KlangModalSynthNode.Mode { frequencyHz = Mathf.Min(16000f, top.frequencyHz * 1.4f), relativeGain = top.relativeGain * 0.7f, t60Seconds = top.t60Seconds * 0.7f });
                }), "klang-button--quiet"));

            static Label Head(string text, float width = 0f)
            {
                Label label = Ui.Text(text);
                if (width > 0f) label.style.width = width; else { label.style.flexGrow = 1; label.style.flexBasis = 0; label.style.width = StyleKeyword.Auto; }
                label.style.unityTextAlign = TextAnchor.MiddleCenter;
                return label;
            }
        }

        private void ShowPresets()
        {
            var menu = new GenericMenu();
            for (int i = 0; i < PreviewMaterial.Count; i++) { var kind = (KlangMaterialKind)i; menu.AddItem(new GUIContent(kind.ToString()), false, () => TakeModes(kind)); }
            menu.ShowAsContext();
        }

        /// <summary>Replaces the modes with the built-in ones of a material. Authors the cell when needed.</summary>
        public void TakeModes(KlangMaterialKind kind)
        {
            if (_matrix == null) return;
            MatrixEdit.Author(_matrix, _key);
            EditModes("Take Modes", cell => { cell.modes.Clear(); cell.modes.AddRange(PreviewMaterial.Of(kind).Modes); });
        }

        private void EditModes(string undo, Action<KlangMaterialMatrixSO.Cell> edit)
        {
            if (_matrix == null || !(MatrixEdit.Find(_matrix, _key) is { } cell)) return;
            EventGraph.Edit(_matrix, undo, () => edit(cell));
            Show(_matrix, _key);
            _changed();
        }

        private void Set(string field, float value)
        {
            if (_matrix == null || !StudioAssets.Set(_matrix, Path + "." + field, value)) return;
            KlangMaterialMatrixSO.Cell cell = MatrixEdit.Find(_matrix, _key)!;
            _modes.Show(PreviewMaterial.ModesOrDefault(cell.modes, _key.Target), cell.sizeScale);
            _changed();
        }

        // ---- layers and tuning ----

        private void ShowDetails(bool authored)
        {
            _details.Clear();
            _serialized?.Dispose();
            _serialized = null;
            if (!authored || _matrix == null) return;
            _serialized = new SerializedObject(_matrix);
            KlangMaterialMatrixSO.Cell cell = MatrixEdit.Find(_matrix, _key)!;

            VisualElement layers = Ui.Panel("Layers", out VisualElement body);
            Layer("Transient", "x", cell.layerGainDb.x, "transients", "Clips. Empty: a filtered impulse");
            Layer("Body", "y", cell.layerGainDb.y, "tails", "Sample tails under the modes");
            Layer("Surface", "z", cell.layerGainDb.z, "surface", _key.Modifier == KlangSurfaceModifier.Dry ? "Clips" : "Clips. Empty: procedural " + _key.Modifier.ToString().ToLowerInvariant());

            VisualElement tuning = Ui.Panel("Tuning", out VisualElement values);
            Bar(values, "Size", "sizeScale", cell.sizeScale, 0.1f, 4f, 1f, Units.Factor, "Bigger sounds lower", true);
            Bar(values, "Damping", "dampingScale", cell.dampingScale, 0.1f, 8f, 1f, Units.Factor, "More damping rings shorter", true);
            Bar(values, "Brightness", "brightness", cell.brightness, 0.1f, 4f, 1f, Units.Factor, "Weight of the high modes", true);
            Bar(values, "Min. speed", "minSpeed", cell.minSpeed, 0f, 3f, 0.15f, Units.Speed, "Slower contacts are silent", false);
            VisualElement scrape = Ui.Panel("Scrape", out VisualElement slide, Ui.Text("hold S over the grid", "klang-caption"));
            Bar(slide, "Roughness", "roughness", cell.roughness, 0f, 1f, 0.5f, Units.Plain, "Smooth to coarse", false);
            Bar(slide, "Tension", "tension", cell.tension, 0f, 1f, 0.3f, Units.Plain, "Loose to squealing", false);
            _details.With(layers, tuning, scrape);

            void Layer(string title, string axis, float gain, string list, string label)
            {
                Bar(body, title, "layerGainDb." + axis, gain, -40f, 12f, 0f, Units.Decibels, "Gain of the " + title.ToLowerInvariant() + " layer", false);
                VisualElement clips = StudioAssets.Field(_serialized!, Path + "." + list, label);
                clips.RegisterCallback<UnityEditor.UIElements.SerializedPropertyChangeEvent>(_ => _changed());
                body.Add(clips);
            }

            void Bar(VisualElement parent, string title, string field, float value, float min, float max, float neutral, Func<float, string> format, string tip, bool logarithmic)
            {
                var bar = new ValueBar(title, min, max, neutral, format, neutral > min && neutral < max ? neutral : (float?)null, logarithmic: logarithmic) { tooltip = tip, name = "cell-" + field };
                bar.SetWithoutNotify(value);
                bar.Changed += v => Set(field, v);
                parent.Add(bar);
            }
        }

        public void Release() { _serialized?.Dispose(); _serialized = null; }

        /// <summary>The modes as stems over a logarithmic frequency axis.</summary>
        private sealed class ModeView : StudioCanvas
        {
            private IReadOnlyList<KlangModalSynthNode.Mode> _modes = Array.Empty<KlangModalSynthNode.Mode>();
            private float _size = 1f;
            private static readonly float[] Marks = { 100f, 300f, 1000f, 3000f, 10000f };

            public ModeView() { this.Class("klang-modes"); tooltip = "Position: pitch. Height: loudness. Tail: ring time."; }
            public void Show(IReadOnlyList<KlangModalSynthNode.Mode> modes, float sizeScale) { _modes = modes; _size = sizeScale; MarkDirtyRepaint(); }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                foreach (float hz in Marks)
                {
                    float x = area.xMin + 5f + (area.width - 10f) * Mathf.Log(hz / 50f) / Mathf.Log(240f);
                    context.painter2D.Line(new Vector2(x, area.yMin), new Vector2(x, area.yMax - 13f), Palette.Grid);
                    context.DrawText(hz < 1000f ? hz.ToString("0") : (hz / 1000f).ToString("0") + "k", new Vector2(x - 7f, area.yMax - 13f), 9f, StudioPalette.Fade(Palette.Text, 0.7f));
                }
                NodeVisual.DrawModes(context.painter2D, new Rect(area.xMin, area.yMin, area.width, area.height - 13f), _modes, _size, Palette);
            }
        }
    }
}
