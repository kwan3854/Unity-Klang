#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Snapshots, ducking, the HDR window and voice groups. A click crossfades to a snapshot, dragging its bar sets the weight by hand.</summary>
    internal sealed class MixerSide : ScrollView
    {
        private sealed class Entry { public KlangSnapshotSO Asset = null!; public VisualElement Row = null!; public ValueBar Weight = null!; public float Shown, Target, Speed; }
        private sealed class Duck { public KlangMixerSO.DuckRule Rule = null!; public ReductionBar Bar = null!; public VisualElement Row = null!; public string Path = ""; }

        private readonly StudioSession _session;
        private readonly List<Entry> _snapshots = new List<Entry>();
        private readonly List<Duck> _ducks = new List<Duck>();
        private readonly VisualElement _snapshotBody, _duckBody;
        private readonly StudioButton _addSnapshot;
        private readonly HdrCard _hdr;
        private readonly GroupsCard _groups;
        private SerializedObject? _serialized;
        private KlangSnapshotSO? _edited;
        private double _last = -1;

        public MixerSide(StudioSession session)
        {
            _session = session;
            this.Class("klang-mixer__side");
            _addSnapshot = new StudioButton(Icon.Plus, "", "Create a snapshot", () => { StudioAssets.Create<KlangSnapshotSO>("New Snapshot"); Rebuild(); }, "klang-button--quiet");
            _hdr = new HdrCard(session);
            _groups = new GroupsCard(session, Rebuild);
            Add(Ui.Panel("Snapshots", out _snapshotBody, new StudioButton(null, "Clear", "Fade back to the plain mixer", () => Activate(null), "klang-button--quiet") { name = "snapshot-clear" }, _addSnapshot));
            Add(Ui.Panel("Ducking", out _duckBody));
            Add(_hdr);
            Add(_groups);
            session.Link.Overrides.Restored += ResetWeights;
        }

        public int SnapshotCount => _snapshots.Count;
        public HdrCard Hdr => _hdr;
        public GroupsCard Groups => _groups;
        /// <summary>The weight shown now, 0 to 1. It moves while a crossfade runs.</summary>
        public float WeightOf(KlangSnapshotSO asset) => _snapshots.Find(s => s.Asset == asset)?.Shown ?? 0f;

        public void Rebuild()
        {
            var weights = new Dictionary<KlangSnapshotSO, Entry>();
            foreach (Entry s in _snapshots) if (s.Asset != null) weights[s.Asset] = s;
            _snapshots.Clear();
            _snapshotBody.Clear();
            _serialized?.Dispose();
            _serialized = null;
            bool isFixed = _session.IsRemote; // a connected game has its own snapshots, and their assets are not to be touched from here
            if (isFixed) _edited = null;
            _addSnapshot.SetEnabled(!isFixed);
            foreach (KlangSnapshotSO asset in StudioAssets.FindAll<KlangSnapshotSO>())
            {
                var entry = new Entry { Asset = asset };
                if (weights.TryGetValue(asset, out Entry? old)) { entry.Shown = old.Shown; entry.Target = old.Target; entry.Speed = old.Speed; }
                string title = StudioAssets.Title(asset);
                int slash = title.LastIndexOf('/');
                entry.Weight = new ValueBar("", 0f, 1f, 0f, Units.Percent, compact: true) { tooltip = "Drag to set the weight by hand", name = "weight" };
                entry.Weight.Changed += v => { entry.Shown = entry.Target = v; _session.SetSnapshot(asset, v, 0.05f); Mark(entry); };
                entry.Weight.AddToClassList("klang-snapshot__weight");
                var button = new StudioButton(null, title.Substring(slash + 1), "Crossfade to '" + title + "' in " + Units.Seconds(asset.fadeInSeconds), () => Activate(asset), "klang-button--quiet") { name = "snapshot" };
                button.AddToClassList("klang-snapshot__name");
                var edit = new StudioButton(Icon.Pencil, "", isFixed ? MixerTab.Fixed : "Edit the overrides", () => { _edited = _edited == asset ? null : asset; Rebuild(); }, "klang-button--quiet").Class("klang-button--small");
                edit.SetEnabled(!isFixed);
                entry.Row = new VisualElement().Class("klang-snapshot").With(Ui.Row(button, entry.Weight, edit));
                if (_edited == asset)
                {
                    _serialized = new SerializedObject(asset);
                    foreach ((string path, string label) in new[] { ("priority", "Priority"), ("fadeInSeconds", "Fade in, s"), ("fadeOutSeconds", "Fade out, s"), ("overrides", "Overrides") })
                        entry.Row.Add(StudioAssets.Field(_serialized, path, label));
                }
                _snapshots.Add(entry);
                _snapshotBody.Add(entry.Row);
                Mark(entry);
            }
            if (_snapshots.Count == 0) _snapshotBody.Add(Ui.Text("No snapshots yet. Create one with +, then list the buses it changes.", "klang-dim", "klang-wrap"));

            _ducks.Clear();
            _duckBody.Clear();
            KlangMixerSO? mixer = _session.MixerAsset;
            for (int i = 0; mixer != null && i < mixer.ducking.Count; i++) AddDuck(mixer, i);
            if (_ducks.Count == 0) _duckBody.Add(Ui.Text(mixer == null ? "Open a mixer to see its ducking rules." : "No rule. A rule turns one bus down while another is loud.", "klang-dim", "klang-wrap"));
            if (mixer != null && !isFixed)
                _duckBody.Add(new StudioButton(Icon.Plus, "Rule", "Add a rule: Voice turns Music down", () => { EventGraph.Edit(mixer, "Add Ducking", () => mixer.ducking.Add(new KlangMixerSO.DuckRule())); Rebuild(); }, "klang-button--quiet"));
            _hdr.Rebuild(mixer);
            _groups.Rebuild(mixer);
        }

        /// <summary>Marks what a connected game has and the asset does not.</summary>
        public void ShowOverrides(StudioOverrides? overrides)
        {
            foreach (Duck duck in _ducks) duck.Row.EnableInClassList("klang-override", overrides != null && overrides.Touches(duck.Path));
            _hdr.EnableInClassList("klang-override", overrides != null && overrides.Touches("hdr."));
        }

        /// <summary>The game has gone back to its own snapshots.</summary>
        private void ResetWeights() { foreach (Entry s in _snapshots) { s.Shown = s.Target = 0f; Mark(s); } }

        private void AddDuck(KlangMixerSO mixer, int index)
        {
            KlangMixerSO.DuckRule rule = mixer.ducking[index];
            string path = "ducking.Array.data[" + index + "].";
            var duck = new Duck { Rule = rule, Bar = new ReductionBar(rule) };
            var trigger = new EnumField(rule.trigger) { tooltip = "While this bus is loud" }; trigger.style.flexGrow = 1; trigger.style.flexBasis = 0;
            var target = new EnumField(rule.target) { tooltip = "this bus goes down" }; target.style.flexGrow = 1; target.style.flexBasis = 0;
            trigger.RegisterValueChangedCallback(e => StudioAssets.Set(mixer, path + "trigger", (int)(KlangBusKind)e.newValue));
            target.RegisterValueChangedCallback(e => StudioAssets.Set(mixer, path + "target", (int)(KlangBusKind)e.newValue));
            if (_session.IsRemote) { trigger.SetEnabled(false); target.SetEnabled(false); trigger.tooltip = target.tooltip = MixerTab.Fixed; }
            duck.Path = path;
            duck.Row = new VisualElement().Class("klang-snapshot").With(
                Ui.Row(trigger, Ui.Text("→"), target, _session.IsRemote ? null : new StudioButton(Icon.Remove, "", "Remove this rule", () => { EventGraph.Edit(mixer, "Remove Ducking", () => mixer.ducking.RemoveAt(index)); Rebuild(); }, "klang-button--quiet").Class("klang-button--small")),
                duck.Bar, Bar("Depth", "depthDb", rule.depthDb, -40f, 0f, -9f, Units.Decibels, 0f), Bar("Threshold", "thresholdDb", rule.thresholdDb, -60f, 0f, -30f, Units.Decibels),
                Bar("Attack", "attackMs", rule.attackMs, 1f, 500f, 40f, Units.Milliseconds), Bar("Hold", "holdMs", rule.holdMs, 0f, 2000f, 200f, Units.Milliseconds), Bar("Release", "releaseMs", rule.releaseMs, 10f, 4000f, 400f, Units.Milliseconds));
            _duckBody.Add(duck.Row);
            _ducks.Add(duck);

            ValueBar Bar(string label, string field, float value, float min, float max, float neutral, Func<float, string> format, float? origin = null)
            {
                var bar = new ValueBar(label, min, max, neutral, format, origin) { name = field };
                bar.Caption!.style.width = 72;
                bar.SetWithoutNotify(value);
                bar.Changed += v => StudioAssets.Set(mixer, path + field, v);
                return bar;
            }
        }

        /// <summary>Crossfades to one snapshot and out of all others. A second click on the active one fades out.</summary>
        public void Activate(KlangSnapshotSO? asset)
        {
            foreach (Entry s in _snapshots)
            {
                float target = s.Asset == asset && s.Target < 0.999f ? 1f : 0f, seconds = target > 0f ? s.Asset.fadeInSeconds : s.Asset.fadeOutSeconds;
                if (Mathf.Approximately(target, s.Target) && Mathf.Approximately(target, s.Shown)) continue;
                s.Target = target;
                s.Speed = Mathf.Abs(target - s.Shown) / Mathf.Max(0.001f, seconds);
                _session.SetSnapshot(s.Asset, target, seconds);
                Mark(s);
            }
        }

        private static void Mark(Entry s) { s.Weight.SetWithoutNotify(s.Shown); s.Row.EnableInClassList("klang-on", s.Target > 0f); }

        public void Tick(double now, Func<KlangBusKind, KlangBusMeter> meterOf)
        {
            float dt = _last < 0 ? 0f : Mathf.Clamp((float)(now - _last), 0f, 0.25f);
            _last = now;
            foreach (Entry s in _snapshots)
            {
                if (Mathf.Approximately(s.Shown, s.Target)) continue;
                s.Shown = Mathf.MoveTowards(s.Shown, s.Target, s.Speed * dt);
                s.Weight.SetWithoutNotify(s.Shown);
            }
            foreach (Duck d in _ducks) d.Bar.Reduction = meterOf(d.Rule.target).GainReductionDb;
            _hdr.Tick(now);
        }

        public void Release() { _session.Link.Overrides.Restored -= ResetWeights; _serialized?.Dispose(); _serialized = null; }

        /// <summary>The last three seconds of gain reduction on the ducked bus.</summary>
        private sealed class ReductionBar : StudioCanvas
        {
            private readonly KlangMixerSO.DuckRule _rule;
            private readonly float[] _history = new float[90];
            private int _head;
            private bool _idle;

            public ReductionBar(KlangMixerSO.DuckRule rule)
            {
                _rule = rule;
                tooltip = "Gain reduction of the ducked bus, last three seconds";
                AddToClassList("klang-curve");
                style.height = 26; style.marginTop = 3;
            }

            private int _skip;
            public float Reduction
            {
                set
                {
                    if ((_skip++ & 1) != 0) return;
                    bool idle = value < 0.05f && _idle;
                    _history[_head] = value;
                    _head = (_head + 1) % _history.Length;
                    _idle = true;
                    foreach (float v in _history) if (v > 0.05f) _idle = false;
                    if (!idle) MarkDirtyRepaint();
                }
            }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float range = Mathf.Max(6f, -_rule.depthDb * 1.3f), step = area.width / (_history.Length - 1), y = area.yMin + 1f + area.height * -_rule.depthDb / range;
                p.Dashed(new Vector2(area.xMin, y), new Vector2(area.xMax, y), Palette.Faint, 1f, 3f);
                p.fillColor = StudioPalette.Fade(Palette.Accent, 0.55f);
                p.BeginPath();
                p.MoveTo(area.min);
                for (int i = 0; i < _history.Length; i++) p.LineTo(new Vector2(area.xMin + i * step, area.yMin + 1f + area.height * Mathf.Clamp01(_history[(_head + i) % _history.Length] / range)));
                p.LineTo(new Vector2(area.xMax, area.yMin));
                p.ClosePath();
                p.Fill();
            }
        }
    }
}
