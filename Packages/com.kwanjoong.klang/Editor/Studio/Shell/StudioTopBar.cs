#nullable enable
using System;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Transport, tabs, listening level and the two badges. The master level here is a trim for listening and is never saved.</summary>
    internal sealed class StudioTopBar : VisualElement
    {
        private const string PlayTip = "Audition what is selected in this tab, or stop it (Space)";
        private readonly StudioSession _session;
        private readonly StudioButton _play, _loop, _mute, _solo;
        private readonly StudioButton[] _tabs;
        private readonly ValueBar _master;
        private readonly LevelBar _level;
        private readonly StudioButton _device;
        private readonly VisualElement _gcBadge;
        private readonly Label _gcText;
        private readonly StudioIcon _gcIcon;

        public StudioTopBar(StudioSession session, (string Title, Icon Icon)[] tabs, Action<int> select, Action audition, Action chooseDevice)
        {
            _session = session;
            this.Class("klang-topbar");
            _play = new StudioButton(Icon.Play, "Play", PlayTip, audition, "klang-button--primary") { name = "play" };
            var stop = new StudioButton(Icon.Stop, "", "Stop everything Studio started", session.StopAll) { name = "stop-all" };
            _loop = new StudioButton(Icon.Loop, "", "Start the audition again when it ends (L)", ToggleLoop, "klang-button--quiet") { name = "loop" };
            Add(new VisualElement().Class("klang-topbar__group").With(_play, stop, _loop));
            Add(new VisualElement().Class("klang-topbar__divider"));

            var strip = new VisualElement().Class("klang-tabs");
            _tabs = new StudioButton[tabs.Length];
            for (int i = 0; i < tabs.Length; i++)
            {
                int index = i;
                _tabs[i] = new StudioButton(tabs[i].Icon, tabs[i].Title, tabs[i].Title + " (" + (i + 1) + ")", () => select(index), "klang-tab") { name = "tab-" + (i + 1) };
                strip.Add(_tabs[i]);
            }
            Add(strip);
            Add(Ui.Spacer());

            _mute = new StudioButton(Icon.Mute, "", "Mute everything, for listening only", () => session.MasterMute = !session.MasterMute, "klang-button--mute") { name = "mute" };
            _solo = new StudioButton(Icon.SoloClear, "Solo", "Clear every solo in the mixer and the music tab", session.ClearSolo, "klang-hide-text") { name = "solo-clear" };
            _level = new LevelBar().Class("klang-level");
            _master = new ValueBar("Master", -40f, 12f, 0f, Units.Decibels, 0f) { name = "master", tooltip = "Listening level. Double-click for 0 dB. Not saved: the mixer's Master fader is the saved one." }.Class("klang-master");
            _master.Changed += session.SetMasterTrim;
            Add(new VisualElement().Class("klang-topbar__group").With(_mute, _solo, _level, _master));
            Add(new VisualElement().Class("klang-topbar__divider"));

            _device = new StudioButton(Icon.Device, "Preview", "", chooseDevice, "klang-hide-text", "klang-device") { name = "device" };
            _device.Add(new StudioIcon(Icon.Chevron).Class("klang-device__chevron"));
            _gcIcon = new StudioIcon(Icon.Unknown);
            _gcText = new Label();
            _gcBadge = new VisualElement { name = "gc-badge" }.Class("klang-badge").With(_gcIcon, _gcText);
            Add(_device);
            Add(_gcBadge);
            session.MixChanged += ShowMix;
            ShowMix();
        }

        public void ToggleLoop() { _session.Loop = !_session.Loop; _loop.IsOn = _session.Loop; }
        public void ShowTab(int index) { for (int i = 0; i < _tabs.Length; i++) _tabs[i].IsOn = i == index; }

        private void ShowMix()
        {
            _mute.IsOn = _session.MasterMute;
            _solo.IsOn = _session.SoloCount > 0;
            _solo.Text = _session.SoloCount > 0 ? "Solo " + _session.SoloCount : "Solo";
            _solo.SetEnabled(_session.SoloCount > 0);
            _master.SetWithoutNotify(_session.MasterTrimDb);
        }

        /// <summary>"GC-safe" needs a definite no from the engine. Unknown stays unknown.</summary>
        public static (string Text, string Style, Icon Icon, string Tooltip) GcStatus(in KlangEngineStats stats, bool isPreview)
        {
            if (stats.AudioThreadAttached == 1) return ("GC-safe", "klang-badge--safe", Icon.Check, "The audio thread is not attached to the scripting runtime, so a garbage collection cannot interrupt sound.");
            if (stats.AudioThreadAttached == 2) return ("GC can interrupt", "klang-badge--hot", Icon.Warning, "The audio thread is attached to the scripting runtime. A garbage collection stops all sound until it ends.");
            return ("GC unknown", "", Icon.Unknown, isPreview ? "The built-in preview says nothing about the audio thread of your game. Start the native engine to find out." : "The engine cannot tell whether its audio thread is attached to the scripting runtime.");
        }

        public void Show(in KlangEngineStats stats, in KlangBusMeter master, double now, bool canAudition = true)
        {
            bool playing = _session.IsAuditioning;
            _play.Text = playing ? "Stop" : "Play";
            _play.Shape = playing ? Icon.Stop : Icon.Play;
            if (_play.enabledSelf != (playing || canAudition))
            {
                _play.SetEnabled(playing || canAudition);
                _play.tooltip = _play.enabledSelf ? PlayTip : "The connected game plays its own sounds. Studio can change them, but not start them";
            }

            _level.Feed(master, now);

            _device.Text = _session.BackendLabel + (stats.SampleRate > 0 ? "  " + (stats.SampleRate / 1000f).ToString("0.#", System.Globalization.CultureInfo.InvariantCulture) + "k/" + stats.BlockFrames : "");
            _device.Shape = _session.IsRemote ? Icon.Link : Icon.Device;
            _device.EnableInClassList("klang-device--live", _session.IsRemote);
            _device.tooltip = "What Studio listens to. " + (_session.IsRemote ? "Connected to " + _session.Link.GameName + " on " + _session.Link.DeviceName + "." : _session.UsesPreview ? "Auditions run on Studio's built-in C# preview: the same formulas as the engine, but not the shipping sound." : "Connected to a Klang engine in this Editor.") + " Click to choose another one.";

            (string text, string style, Icon icon, string tooltip) = GcStatus(stats, _session.UsesPreview);
            _gcText.Set(text);
            _gcIcon.Shape = icon;
            _gcBadge.tooltip = tooltip;
            _gcBadge.EnableInClassList("klang-badge--safe", style == "klang-badge--safe");
            _gcBadge.EnableInClassList("klang-badge--hot", style == "klang-badge--hot");
        }

        /// <summary>Two thin horizontal bars: left and right peak.</summary>
        private sealed class LevelBar : StudioCanvas
        {
            private MeterBallistics _left, _right;
            private QuadBatch _quads = QuadBatch.Create(8);
            private bool _idle;

            public void Feed(in KlangBusMeter meter, double now)
            {
                _left.Feed(meter.PeakL, meter.RmsL, now); _right.Feed(meter.PeakR, meter.RmsR, now);
                bool idle = _left.IsSilent && _right.IsSilent;
                if (!idle || !_idle) MarkDirtyRepaint();
                _idle = idle;
            }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Bar(_left, area.yMin); Bar(_right, area.yMin + area.height * 0.5f + 0.5f);
                _quads.Flush(context);

                void Bar(in MeterBallistics level, float y)
                {
                    float height = area.height * 0.5f - 1f;
                    _quads.Add(new Rect(area.xMin, y, area.width, height), Palette.Well);
                    _quads.Add(new Rect(area.xMin, y, area.width * MixerGraph.ToHeight(level.PeakDb), height), Palette.Level(level.PeakDb));
                    if (level.HoldDb > -60f) _quads.Add(new Rect(area.xMin + area.width * MixerGraph.ToHeight(level.HoldDb) - 1f, y, 1.5f, height), Palette.Text);
                }
            }
        }
    }
}
