#nullable enable
using System;
using System.Globalization;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The HDR window of the mixer: which part of the loudness of the world fits into the speakers. The picture shows the
    /// window at rest, the highest place it may move to, and where the engine has it now.
    /// </summary>
    internal sealed class HdrCard : VisualElement
    {
        private readonly StudioSession _session;
        private readonly StudioButton _on;
        private readonly VisualElement _body;
        private readonly WindowView _view = new WindowView();
        private readonly Label _state = Ui.Text("", "klang-caption", "klang-wrap");

        public HdrCard(StudioSession session)
        {
            _session = session;
            _on = new StudioButton(null, "On", "Loud events push quiet ones down for a moment, so an explosion feels loud without more level", Toggle) { name = "hdr-on" };
            Add(Ui.Panel("HDR loudness", out _body, _on));
        }

        private KlangMixerSO? Mixer => _session.MixerAsset;

        private void Toggle()
        {
            if (Mixer == null) return;
            StudioAssets.Set(Mixer, "hdr.Enabled", !Mixer.hdr.Enabled);
            Rebuild(Mixer);
        }

        public void Rebuild(KlangMixerSO? mixer)
        {
            _body.Clear();
            _on.SetEnabled(mixer != null);
            _on.IsOn = mixer != null && mixer.hdr.Enabled;
            _on.Text = _on.IsOn ? "On" : "Off";
            if (mixer == null) { _body.Add(Ui.Text("Open a mixer to set its loudness window.", "klang-dim", "klang-wrap")); return; }
            KlangHdrSettings hdr = mixer.hdr;
            _view.Settings = hdr;
            _state.text = hdr.Enabled ? "Events above the window move it up; it comes back down slowly. Set the HDR level of loud events in the Events tab." : "Off: every event plays at its own level.";
            _body.With(_view, _state);
            if (!hdr.Enabled) return;
            Bar("Window top", "WindowTopDb", hdr.WindowTopDb, -60f, 0f, -14f, Decibels, "Where the window rests. An event at this level plays as loud as it was made", 0f);
            Bar("Window size", "WindowSizeDb", hdr.WindowSizeDb, 12f, 96f, 40f, static v => v.ToString("0", CultureInfo.InvariantCulture) + " dB", "Events below the bottom of the window are not heard");
            Bar("Highest top", "MaxTopDb", hdr.MaxTopDb, 0f, 60f, 24f, Decibels, "The window never moves higher than this");
            Bar("Strength", "Strength", hdr.Strength, 0f, 1f, 1f, Units.Percent, "How much of the way up is taken from the quiet events");
            Bar("Attack", "AttackMs", hdr.AttackMs, 1f, 200f, 10f, Units.Milliseconds, "How fast it moves up", log: true);
            Bar("Hold", "HoldMs", hdr.HoldMs, 0f, 2000f, 100f, Units.Milliseconds, "How long it stays up after the loud event");
            Bar("Release", "ReleaseDbPerSecond", hdr.ReleaseDbPerSecond, 1f, 200f, 20f, static v => v.ToString("0", CultureInfo.InvariantCulture) + " dB/s", "How fast it comes down", log: true);
            Bar("Soft edge", "KneeDb", hdr.KneeDb, 1f, 24f, 6f, static v => v.ToString("0.0", CultureInfo.InvariantCulture) + " dB", "Events fade out over this range at the bottom of the window");

            void Bar(string label, string field, float value, float min, float max, float neutral, Func<float, string> format, string tip, float? origin = null, bool log = false)
            {
                var bar = new ValueBar(label, min, max, neutral, format, origin, logarithmic: log) { name = "hdr-" + field, tooltip = tip };
                bar.Caption!.style.width = 86;
                bar.SetWithoutNotify(value);
                bar.Changed += v => { if (StudioAssets.Set(mixer, "hdr." + field, v)) _view.Settings = mixer.hdr; };
                _body.Add(bar);
            }
        }

        private static string Decibels(float v) => v.ToString("+0.0;-0.0;0.0", CultureInfo.InvariantCulture) + " dB";

        public void Tick(double now)
        {
            float top = float.NaN;
            if (_session.Engine is IKlangHdr engine) { if (engine.TryReadHdr(out float high, out _)) top = high; }
            else if (_session.IsRemote && _session.Live is { Data: { HasStats: true } } live) top = live.Data.Stats.hdr_window_top_db;
            _view.Live = _view.Settings.Enabled && !float.IsInfinity(top) ? top : float.NaN;
        }

        private sealed class WindowView : StudioCanvas
        {
            private const float Low = -80f, High = 60f;
            private KlangHdrSettings _settings;
            private float _live = float.NaN;

            public WindowView()
            {
                AddToClassList("klang-curve");
                style.height = 72;
                tooltip = "Loudness in the world, from quiet to loud. Filled: the window at rest. Outline: as high as it can go. Line: where it is now";
            }

            public KlangHdrSettings Settings { get => _settings; set { _settings = value; MarkDirtyRepaint(); } }
            public float Live { set { if (_live.Equals(value) || Mathf.Abs(_live - value) < 0.05f) return; _live = value; MarkDirtyRepaint(); } }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float X(float db) => Mathf.Lerp(area.xMin + 5f, area.xMax - 5f, Mathf.InverseLerp(Low, High, db));
                for (int db = -60; db <= 40; db += 20)
                {
                    p.Line(new Vector2(X(db), area.yMin), new Vector2(X(db), area.yMax - 14f), Palette.Grid);
                    if (db % 40 != 0 && area.width < 260f) continue;
                    string text = db > 0 ? "+" + db : db.ToString(CultureInfo.InvariantCulture);
                    context.DrawText(text, new Vector2(X(db) - text.Length * 2.7f, area.yMax - 13f), 9f, StudioPalette.Fade(Palette.Text, 0.62f));
                }

                float top = _settings.WindowTopDb, size = _settings.WindowSizeDb, height = 14f, y = area.yMin + 8f;
                Color color = _settings.Enabled ? Palette.Accent : Palette.Virtual;
                var rest = new Rect(X(top - size), y, X(top) - X(top - size), height);
                p.FillRect(rest, StudioPalette.Fade(color, 0.42f), 3f);
                p.FillRect(new Rect(rest.xMax - 2f, y - 2f, 2f, height + 4f), color);
                // The soft edge: the last part of the window fades out.
                float knee = Mathf.Min(rest.width, X(top - size + _settings.KneeDb) - rest.xMin);
                p.FillRect(new Rect(rest.xMin, y, knee, height), StudioPalette.Fade(Palette.Well, 0.55f), 3f);
                if (!_settings.Enabled) return;

                float highest = Mathf.Max(top, _settings.MaxTopDb), y2 = y + height + 7f;
                var moved = new Rect(X(highest - size), y2, X(highest) - X(highest - size), height);
                p.strokeColor = Palette.Virtual; p.lineWidth = 1f;
                p.BeginPath(); p.MoveTo(moved.min); p.LineTo(new Vector2(moved.xMax, moved.yMin)); p.LineTo(moved.max); p.LineTo(new Vector2(moved.xMin, moved.yMax)); p.ClosePath(); p.Stroke();
                if (!float.IsNaN(_live)) p.FillRect(new Rect(X(_live) - 1f, area.yMin + 2f, 2f, area.height - 18f), Palette.Text);
            }
        }
    }

    /// <summary>Limits that several events share. An event names its group in the Events tab.</summary>
    internal sealed class GroupsCard : VisualElement
    {
        private readonly StudioSession _session;
        private readonly Action _rebuild;
        private readonly VisualElement _body;
        private readonly StudioButton _add;

        public GroupsCard(StudioSession session, Action rebuild)
        {
            _session = session;
            _rebuild = rebuild;
            _add = new StudioButton(Icon.Plus, "", "Add a group", AddGroup, "klang-button--quiet") { name = "add-group" };
            Add(Ui.Panel("Voice groups", out _body, _add));
        }

        public int Count { get; private set; }

        private void AddGroup()
        {
            if (!(_session.MixerAsset is { } mixer) || mixer.polyphonyGroups.Count >= 63) return;
            int id = 1;
            while (mixer.polyphonyGroups.Exists(g => g != null && g.id == id)) id++;
            EventGraph.Edit(mixer, "Add Voice Group", () => mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = id, name = "Group " + id }));
            _rebuild();
        }

        public void Rebuild(KlangMixerSO? mixer)
        {
            _body.Clear();
            // The limits of a running game are part of its bank: the link cannot move them.
            bool isFixed = _session.IsRemote;
            _add.SetEnabled(mixer != null && !isFixed);
            Count = mixer != null ? mixer.polyphonyGroups.Count : 0;
            if (mixer == null || Count == 0)
            {
                _body.Add(Ui.Text(mixer == null ? "Open a mixer to see its groups." : "No group. A group is one limit for several events, such as all debris.", "klang-dim", "klang-wrap"));
                return;
            }

            var users = new int[64];
            foreach (KlangEventSO asset in StudioAssets.FindAll<KlangEventSO>()) if (asset.polyphonyGroup > 0 && asset.polyphonyGroup < 64) users[asset.polyphonyGroup]++;
            for (int i = 0; i < mixer.polyphonyGroups.Count; i++)
            {
                if (!(mixer.polyphonyGroups[i] is { } group)) continue;
                int index = i;
                string path = "polyphonyGroups.Array.data[" + i + "].";
                var name = new TextField { value = group.name, isDelayed = true, tooltip = "Name of group " + group.id }.Class("klang-grow");
                name.RegisterValueChangedCallback(e => StudioAssets.Set(mixer, path + "name", e.newValue));
                var steal = new EnumField(group.steal) { name = "group-steal", tooltip = "What happens when the group is full" };
                steal.RegisterValueChangedCallback(e => StudioAssets.Set(mixer, path + "steal", (int)(KlangEventSO.Steal)e.newValue));
                var limit = new ValueBar("At most", 1f, 128f, 16f, static v => Mathf.RoundToInt(v).ToString(CultureInfo.InvariantCulture), logarithmic: true) { name = "group-limit", tooltip = "Instances of all its events together", TypedMax = 1024f };
                limit.Caption!.style.width = 72;
                limit.SetWithoutNotify(group.maxInstances);
                limit.Changed += v => StudioAssets.Set(mixer, path + "maxInstances", Mathf.RoundToInt(v));
                int used = group.id > 0 && group.id < 64 ? users[group.id] : 0;
                VisualElement row = new VisualElement { name = "group" }.Class("klang-snapshot").With(
                    Ui.Row(Ui.Number(group.id.ToString(CultureInfo.InvariantCulture), "klang-group__id"), name, isFixed ? null : new StudioButton(Icon.Remove, "", used > 0 ? "Remove this group. " + used + " events name it" : "Remove this group", () => { EventGraph.Edit(mixer, "Remove Voice Group", () => mixer.polyphonyGroups.RemoveAt(index)); _rebuild(); }, "klang-button--quiet").Class("klang-button--small")),
                    limit, steal, Ui.Text(used == 0 ? "No event uses it yet" : used == 1 ? "1 event" : used + " events", "klang-caption"));
                if (isFixed) { row.SetEnabled(false); row.tooltip = MixerTab.Fixed; }
                _body.Add(row);
            }
        }
    }
}
