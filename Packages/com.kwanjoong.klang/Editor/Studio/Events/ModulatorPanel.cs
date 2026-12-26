#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEditor.UIElements;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>LFOs, random offsets and envelopes of one event. Each line says what it moves, by how much, and shows the curve.</summary>
    internal sealed class ModulatorPanel : VisualElement
    {
        private readonly KlangEventSO _asset;
        private readonly Action _edited;
        private readonly VisualElement _body;
        private KlangModulatorSO? _open;

        public ModulatorPanel(KlangEventSO asset, Action edited)
        {
            _asset = asset;
            _edited = edited;
            name = "modulators";
            StudioButton add = null!;
            add = new StudioButton(Icon.Plus, "", "Move something with an LFO, a random offset or an envelope", () => ShowAddMenu(add), "klang-button--quiet") { name = "add-modulator" };
            Add(Ui.Panel("Modulators", out _body, add));
            Rebuild();
        }

        public int Count => _asset.modulators.Count;

        private void ShowAddMenu(VisualElement anchor)
        {
            var menu = new GenericMenu();
            foreach (KlangModulatorSO asset in StudioAssets.FindAll<KlangModulatorSO>()) menu.AddItem(new GUIContent(StudioAssets.Title(asset).Replace('/', '\u2215')), false, () => AddRoute(asset));
            menu.AddSeparator("");
            foreach (KlangModulatorSO.Kind kind in new[] { KlangModulatorSO.Kind.Lfo, KlangModulatorSO.Kind.Random, KlangModulatorSO.Kind.Envelope })
                menu.AddItem(new GUIContent("New " + Title(kind)), false, () => AddRoute(Create(kind)));
            menu.DropDown(anchor.worldBound);
        }

        private static string Title(KlangModulatorSO.Kind kind) => kind == KlangModulatorSO.Kind.Lfo ? "LFO" : kind == KlangModulatorSO.Kind.Random ? "Random Offset" : "Envelope";

        public static KlangModulatorSO Create(KlangModulatorSO.Kind kind) => StudioAssets.Create<KlangModulatorSO>(Title(kind), m =>
        {
            m.kind = kind;
            if (kind != KlangModulatorSO.Kind.Envelope) return;
            m.attackMs = 20f; m.decayMs = 200f; m.sustain = 0.6f; m.releaseMs = 300f;
        });

        /// <summary>A new modulator starts with an effect one can hear: a gentle tremolo.</summary>
        public void AddRoute(KlangModulatorSO modulator)
        {
            EventGraph.Edit(_asset, "Add Modulator", () => _asset.modulators.Add(new KlangModulatorRoute { modulator = modulator, target = KlangRtpcCurve.Target.GainDb, amount = 3f }));
            _open = modulator;
            Changed();
        }

        private void Changed() { _edited(); Rebuild(); }

        private void Rebuild()
        {
            _body.Clear();
            if (_asset.modulators.Count == 0) _body.Add(Ui.Text("Nothing moves by itself. Add an LFO for tremolo or vibrato, or a random offset per start.", "klang-dim", "klang-wrap"));
            for (int i = 0; i < _asset.modulators.Count; i++) if (_asset.modulators[i] is { } route) AddRow(route, i);
        }

        private void AddRow(KlangModulatorRoute route, int index)
        {
            string path = "modulators.Array.data[" + index + "].";
            var view = new ModulatorView(route);
            var source = new ObjectField { objectType = typeof(KlangModulatorSO), allowSceneObjects = false, value = route.modulator, tooltip = "The modulator. Several events can share one" }.Class("klang-grow");
            source.RegisterValueChangedCallback(e => { EventGraph.Edit(_asset, "Modulator", () => route.modulator = e.newValue as KlangModulatorSO); Changed(); });
            bool isOpen = route.modulator != null && route.modulator == _open;
            var edit = new StudioButton(Icon.Pencil, "", "Edit the shape", () => { _open = isOpen ? null : route.modulator; Rebuild(); }, "klang-button--quiet").Class("klang-button--small");
            edit.IsOn = isOpen;
            edit.SetEnabled(route.modulator != null);
            var remove = new StudioButton(Icon.Remove, "", "Remove from this event. The modulator asset stays", () => { EventGraph.Edit(_asset, "Remove Modulator", () => _asset.modulators.RemoveAt(index)); Changed(); }, "klang-button--quiet").Class("klang-button--small");

            var target = new EnumField(route.target) { name = "modulator-target", tooltip = "What it moves" }.Class("klang-grow");
            target.RegisterValueChangedCallback(e =>
            {
                // Another unit: 3 dB would be a quarter of an octave of vibrato, but far too much for a weight.
                var next = (KlangRtpcCurve.Target)e.newValue;
                float scaled = route.amount / ModulatorShape.UnitOf(route.target).Range * ModulatorShape.UnitOf(next).Range;
                EventGraph.Edit(_asset, "Modulator Target", () => { route.target = next; route.amount = (float)Math.Round(scaled, 2); });
                Changed();
            });
            var layers = new List<int> { 0 };
            foreach (EventGraph.Row row in EventGraph.Rows(_asset)) layers.Add(row.Node.id);
            if (!layers.Contains(route.nodeId)) layers.Add(route.nodeId);
            var layer = new PopupField<int>(layers, route.nodeId, LayerName, LayerName) { tooltip = "On the whole event or on one layer" }.Class("klang-grow");
            layer.RegisterValueChangedCallback(e => { StudioAssets.Set(_asset, path + "nodeId", e.newValue); _edited(); });

            (float range, Func<float, string> format) = ModulatorShape.UnitOf(route.target);
            var amount = new ValueBar("Amount", -range, range, 0f, format, 0f) { name = "modulator-amount", tooltip = "The change at full depth" };
            amount.Caption!.style.width = 64;
            amount.SetWithoutNotify(route.amount);
            amount.Changed += v => { StudioAssets.Set(_asset, path + "amount", v); view.MarkDirtyRepaint(); _edited(); };

            VisualElement box = new VisualElement { name = "modulator" }.Class("klang-snapshot").With(Ui.Row(new StudioIcon(Icon.Modulator), source, edit, remove), view, Ui.Row(target, layer), amount);
            if (isOpen) AddShape(box, route.modulator!, view);
            _body.Add(box);
        }

        private string LayerName(int id) => id == 0 ? "Whole event" : EventGraph.Find(_asset, id) is { } node ? string.IsNullOrEmpty(node.label) ? EventGraph.KindName(node.GetType()) : node.label : "Missing layer " + id;

        private void AddShape(VisualElement box, KlangModulatorSO m, ModulatorView view)
        {
            int users = 0;
            foreach (KlangEventSO other in StudioAssets.FindAll<KlangEventSO>()) if (other.modulators.Exists(r => r != null && r.modulator == m)) users++;
            if (users > 1) box.Add(Ui.Text("Shared by " + users + " events: a change here is heard in all of them.", "klang-caption", "klang-wrap"));
            var kind = new EnumField(m.kind).Class("klang-grow");
            kind.RegisterValueChangedCallback(e => { StudioAssets.Set(m, "kind", (int)(KlangModulatorSO.Kind)e.newValue); Rebuild(); _edited(); });
            var wave = new EnumField(m.wave).Class("klang-grow");
            wave.RegisterValueChangedCallback(e => { StudioAssets.Set(m, "wave", (int)(KlangModulatorSO.Wave)e.newValue); Rebuild(); _edited(); });
            bool isLfo = m.kind == KlangModulatorSO.Kind.Lfo;
            box.Add(Ui.Row(kind, isLfo ? wave : null));
            if (isLfo)
            {
                Bar("Rate", "rateHz", m.rateHz, 0.05f, 200f, 1f, static v => v.ToString(v < 10f ? "0.00" : "0.0", System.Globalization.CultureInfo.InvariantCulture) + " Hz", true).TypedMin = 0.001f;
                Bar("Phase", "phase", m.phase, 0f, 1f, 0f, static v => (v * 360f).ToString("0", System.Globalization.CultureInfo.InvariantCulture) + "°");
                if (m.wave == KlangModulatorSO.Wave.Square) Bar("Pulse width", "pulseWidth", m.pulseWidth, 0.01f, 0.99f, 0.5f, Units.Percent);
            }

            if (m.kind == KlangModulatorSO.Kind.Envelope)
            {
                foreach ((string label, string field, float value, float max) in new[] { ("Delay", "delayMs", m.delayMs, 2000f), ("Attack", "attackMs", m.attackMs, 2000f), ("Hold", "holdMs", m.holdMs, 2000f), ("Decay", "decayMs", m.decayMs, 4000f), ("Release", "releaseMs", m.releaseMs, 4000f) })
                    Bar(label, field, value, 0f, max, 0f, Units.Milliseconds).TypedMax = 60000f;
                Bar("Sustain", "sustain", m.sustain, 0f, 1f, 1f, Units.Percent);
            }

            Bar("Depth", "depth", m.depth, 0f, 1f, 1f, Units.Percent).tooltip = "Scales the amount of every event that uses it";
            if (!isLfo) return;
            Flag("Runs freely", "freeRun", m.freeRun, "The phase follows the engine clock, so all events move together");
            Flag("Audio rate", "audioRate", m.audioRate, "Tremolo above 20 Hz, for gain only, with a sine or a triangle. Studio's C# preview plays it in steps of 5 ms");

            ValueBar Bar(string label, string field, float value, float min, float max, float neutral, Func<float, string> format, bool log = false)
            {
                var bar = new ValueBar(label, min, max, neutral, format, logarithmic: log) { name = "shape-" + field };
                bar.Caption!.style.width = 64;
                bar.SetWithoutNotify(value);
                bar.Changed += v => { StudioAssets.Set(m, field, v); view.MarkDirtyRepaint(); _edited(); };
                box.Add(bar);
                return bar;
            }

            void Flag(string label, string field, bool value, string tip)
            {
                var toggle = new Toggle(label) { value = value, tooltip = tip };
                toggle.RegisterValueChangedCallback(e => { StudioAssets.Set(m, field, e.newValue); _edited(); });
                box.Add(toggle);
            }
        }
    }
}
