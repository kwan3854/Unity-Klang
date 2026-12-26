#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using UnityEditor;
using UnityEditor.UIElements;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Tab 4: segments on a bar grid, stem mix, changes on the beat, and stingers. Everything works while it plays.</summary>
    internal sealed class MusicTab : StudioTab, IDisposable
    {
        public const int MaxStems = 8;

        private readonly AssetPicker<KlangMusicTrackSO> _picker;
        private readonly VisualElement _page = new VisualElement().Class("klang-music");
        private readonly Label _position = Ui.Number("-.-", "klang-music__position"), _queueText = Ui.Text("", "klang-ellipsis"), _message = Ui.Text("", "klang-dim", "klang-ellipsis");
        private readonly BeatDots _dots = new BeatDots();
        private readonly VisualElement _queue, _playhead = new VisualElement { pickingMode = PickingMode.Ignore }.Class("klang-playhead");
        private readonly StudioButton _cancel, _metronome;
        private readonly List<VisualElement> _segmentRows = new List<VisualElement>();
        private readonly List<StemClip> _clips = new List<StemClip>();
        private readonly List<(string Stem, StudioButton Mute, StudioButton Solo)> _stemButtons = new List<(string, StudioButton, StudioButton)>();
        private readonly List<VisualElement> _rules = new List<VisualElement>();
        private VisualElement? _lanes;
        private int _segment, _playing = -1;
        private string _queued = "";
        private KlangQuantize _queuedAt;

        public MusicTab(StudioSession session, StudioState state) : base(session, state)
        {
            _picker = new AssetPicker<KlangMusicTrackSO>("Track", Open, CreateTrack);
            _picker.With(Ui.Spacer(), _message);
            _cancel = new StudioButton(null, "Cancel", "Keep the current segment (Esc)", () => Cancel(), "klang-button--quiet") { name = "cancel" };
            _queue = new VisualElement { name = "queue" }.Class("klang-music__queue").With(_queueText, _cancel);
            _metronome = new StudioButton(Icon.Metronome, "", "Click on every beat, in the built-in preview only", () => { session.Preview.Music.Metronome = !session.Preview.Music.Metronome; _metronome!.IsOn = session.Preview.Music.Metronome; }) { name = "metronome" };
            this.With(_picker, _page);
            session.StemsChanged += ShowStemStates;
            Refresh();
        }

        public KlangMusicTrackSO? Track => State.track;
        public int ShownSegment => _segment;
        public string Queued => Session.PlaysOnPreview ? Session.Preview.Music.PendingSegment : _queued;
        public IReadOnlyList<StemClip> Clips => _clips;

        public void Dispose() => Session.StemsChanged -= ShowStemStates;

        public void Open(KlangMusicTrackSO? track) { Session.StopAll(); State.track = track; _segment = 0; _playing = -1; _queued = ""; Refresh(); }

        private static KlangMusicTrackSO CreateTrack() => StudioAssets.Create<KlangMusicTrackSO>("New Track", static t =>
        {
            foreach (string name in new[] { "Drums", "Bass", "Melody" }) t.stems.Add(new KlangMusicTrackSO.Stem { name = name });
            t.segments.Add(new KlangMusicTrackSO.Segment { name = "Intro", bars = 8 });
        });

        public override void Refresh()
        {
            _picker.SetWithoutNotify(Track);
            _page.Clear(); _segmentRows.Clear(); _clips.Clear(); _stemButtons.Clear(); _rules.Clear();
            _lanes = null;
            if (Track == null)
            {
                _page.Add(Ui.Empty(Icon.Music, "No track open", "A track holds segments with one clip per stem, and the rules for changing between them on the beat.",
                    new StudioButton(Icon.Plus, "New track", "Create a track with three stems", () => Open(CreateTrack()), "klang-button--primary") { name = "new-track" }));
                return;
            }
            Session.Preview.Music.Register(Track);
            _segment = Mathf.Clamp(_segment, 0, Mathf.Max(0, Track.segments.Count - 1));
            _page.With(Transport(Track), new VisualElement().Class("klang-row", "klang-grow").With(Segments(Track), Lanes(Track)),
                new VisualElement().Class("klang-music__bottom").With(StemMix(Track), Transitions(Track), Stingers(Track)));
            _page[1].style.alignItems = Align.Stretch;
            ShowStemStates();
            ShowPlayback();
        }

        private void Later() => schedule.Execute(Refresh);
        private void Set(string path, float value) { StudioAssets.Set(Track!, path, value); }
        private void Edit(string undo, Action edit) { EventGraph.Edit(Track!, undo, edit); Later(); }

        // ---- transport ----

        private VisualElement Transport(KlangMusicTrackSO track)
        {
            var bpm = new ValueBar("BPM", 40f, 240f, 120f, static v => v.ToString("0.0", CultureInfo.InvariantCulture)) { name = "bpm", TypedMin = 20f, TypedMax = 400f, tooltip = "Quarter notes per minute. Enter to type 20 to 400" }.Class("klang-music__tempo");
            bpm.SetWithoutNotify(track.bpm);
            bpm.Changed += v => { Set("bpm", Mathf.Round(v * 10f) / 10f); ShowClips(); };
            var beats = new IntegerField { value = track.beatsPerBar, isDelayed = true, name = "beats-per-bar", tooltip = "Beats per bar, 1 to 16" };
            beats.style.width = 34;
            beats.RegisterValueChangedCallback(e => { StudioAssets.Set(track, "beatsPerBar", Mathf.Clamp(e.newValue, 1, 16)); Later(); });
            // For a list of int the second argument is an index, not the value.
            var units = new List<int> { 2, 4, 8, 16 };
            var unit = new PopupField<int>(units, Mathf.Max(0, units.IndexOf(track.beatUnit))) { tooltip = "Note value of one beat", name = "beat-unit" };
            unit.RegisterValueChangedCallback(e => { StudioAssets.Set(track, "beatUnit", e.newValue); Later(); });
            return new VisualElement().Class("klang-music__transport").With(_position, _dots, bpm, beats, Ui.Text("/"), unit, _metronome, Ui.Spacer(), _queue);
        }

        // ---- segments ----

        private VisualElement Segments(KlangMusicTrackSO track)
        {
            var list = new ScrollView().Class("klang-segments");
            for (int i = 0; i < track.segments.Count; i++)
            {
                int index = i;
                KlangMusicTrackSO.Segment segment = track.segments[i];
                VisualElement row = new VisualElement { focusable = true, name = "segment-" + i, tooltip = "Click to change to this segment with its rule" }.Class("klang-segment").With(
                    Ui.Column(Ui.Text(segment.name, "klang-segment__name"), Ui.Text(segment.bars + " bars, " + Units.Seconds((float)MusicMath.SegmentSeconds(track, segment)) + (segment.loop ? "" : ", once"), "klang-caption")).Class("klang-grow"),
                    new StudioIcon(segment.loop ? Icon.Loop : Icon.Timeline));
                row.RegisterCallback<ClickEvent>(_ => { row.Focus(); Queue(index); });
                row.RegisterCallback<KeyDownEvent>(e => { if (e.keyCode == KeyCode.Return) { Queue(index); e.StopPropagation(); } });
                _segmentRows.Add(row);
                list.Add(row);
            }
            list.Add(new StudioButton(Icon.Plus, "Segment", "Add a segment", () => Edit("Add Segment", () => { track.segments.Add(new KlangMusicTrackSO.Segment { name = "Segment " + (track.segments.Count + 1) }); _segment = track.segments.Count - 1; }), "klang-button--quiet") { name = "add-segment" });
            return list;
        }

        /// <summary>Shows a segment and changes to it: at once when nothing plays, otherwise with its rule.</summary>
        public void Queue(int index)
        {
            if (Track == null || index < 0 || index >= Track.segments.Count) return;
            string from = _playing >= 0 && _playing < Track.segments.Count ? Track.segments[_playing].name : "";
            if (_playing < 0) { ShowSegment(index); Start(index); return; }
            TransitionTo(index, MusicMath.FindRule(Track, from, Track.segments[index].name)?.at ?? KlangQuantize.NextBar);
        }

        public void TransitionTo(int index, KlangQuantize at)
        {
            if (Track == null) return;
            if (_playing < 0) { Start(index); return; }
            KlangResult result = Session.TransitionTo(Track.segments[index].name, at);
            _message.text = result.IsOk ? "" : result.Error.ToString();
            if (!result.IsOk) return;
            _queued = Track.segments[index].name; _queuedAt = at;
            ShowPlayback();
        }

        private bool Start(int index)
        {
            if (Track == null || Track.segments.Count == 0) return false;
            KlangResult result = Session.PlayTrack(Track);
            if (result.IsOk && index > 0) Session.TransitionTo(Track.segments[index].name, KlangQuantize.Immediate);
            _message.text = result.IsOk ? "" : result.Error == KlangError.UnknownEvent ? "Give the track a key in its Inspector first" : result.Error.ToString();
            ShowPlayback();
            return result.IsOk;
        }

        public void ShowSegment(int index)
        {
            if (_segment == index) return;
            _segment = index;
            Later();
        }

        // ---- lanes ----

        private VisualElement Lanes(KlangMusicTrackSO track)
        {
            VisualElement lanes = _lanes = new VisualElement().Class("klang-lanes");
            if (track.segments.Count == 0) { lanes.Add(Ui.Empty(Icon.Timeline, "No segments yet", "Add a segment on the left, then drop one clip per stem.")); return lanes; }
            KlangMusicTrackSO.Segment segment = track.segments[_segment];
            string path = "segments.Array.data[" + _segment + "].";

            var name = new TextField { value = segment.name, isDelayed = true, tooltip = "Segment name" }; name.style.width = 130;
            name.RegisterValueChangedCallback(e => { StudioAssets.Set(track, path + "name", e.newValue); Later(); });
            var bars = new IntegerField("Bars") { value = segment.bars, isDelayed = true, name = "bars" }; bars.labelElement.style.minWidth = 0; bars.style.width = 80;
            bars.RegisterValueChangedCallback(e => { StudioAssets.Set(track, path + "bars", Mathf.Clamp(e.newValue, 1, 999)); Later(); });
            var loop = new Toggle("Loop") { value = segment.loop }; loop.labelElement.style.minWidth = 0;
            loop.RegisterValueChangedCallback(e => { StudioAssets.Set(track, path + "loop", e.newValue); Later(); });
            var exits = new TextField("Exit bars") { value = string.Join(", ", segment.exitBars), isDelayed = true, name = "exit-bars", tooltip = "Bars after which a 'next marker' change may leave, such as 2, 4" }; exits.labelElement.style.minWidth = 0; exits.style.width = 150;
            exits.RegisterValueChangedCallback(e => Edit("Exit Bars", () => { segment.exitBars.Clear(); foreach (string part in e.newValue.Split(',')) if (int.TryParse(part.Trim(), out int bar) && bar > 0) segment.exitBars.Add(bar); }));
            StudioButton addStem = new StudioButton(Icon.Plus, "Stem", "Add a stem to the whole track (up to 8)", () => Edit("Add Stem", () => track.stems.Add(new KlangMusicTrackSO.Stem { name = "Stem " + (track.stems.Count + 1) }))) { name = "add-stem" };
            addStem.SetEnabled(track.stems.Count < MaxStems);
            var ruler = new BarRuler();
            ruler.Show(track, segment);
            var scroll = new ScrollView().Class("klang-grow");
            lanes.With(new VisualElement().Class("klang-lanes__head").With(name, bars, loop, exits, Ui.Spacer(), addStem,
                new StudioButton(Icon.Remove, "Segment", "Delete this segment", () => Edit("Delete Segment", () => track.segments.RemoveAt(_segment)), "klang-button--quiet", "klang-hide-text") { name = "remove-segment" }), ruler, scroll);
            for (int i = 0; i < track.stems.Count; i++) scroll.Add(Lane(track, segment, i));
            if (track.stems.Count == 0) scroll.Add(Ui.Text("Add a stem to get a lane for its clips.", "klang-dim").Class("klang-panel__body"));
            lanes.Add(_playhead);
            return lanes;
        }

        private VisualElement Lane(KlangMusicTrackSO track, KlangMusicTrackSO.Segment segment, int stem)
        {
            var name = new TextField { value = track.stems[stem].name, isDelayed = true, tooltip = "Stem name" }.Class("klang-lane__name");
            name.RegisterValueChangedCallback(e => { StudioAssets.Set(track, "stems.Array.data[" + stem + "].name", e.newValue); Later(); });
            AudioClip? clip = stem < segment.clips.Count ? segment.clips[stem] : null;
            var field = new ObjectField { objectType = typeof(AudioClip), allowSceneObjects = false, value = clip, tooltip = "Clip of this stem in this segment" };
            field.RegisterValueChangedCallback(e => SetClip(segment, stem, e.newValue as AudioClip));
            var view = new StemClip();
            view.Show(track, segment, clip);
            ClipDrop.Register(view, dropped => SetClip(segment, stem, dropped[0]));
            _clips.Add(view);
            (StudioButton mute, StudioButton solo) = MuteSolo(track, track.stems[stem].name);
            return new VisualElement().Class("klang-lane").With(new VisualElement().Class("klang-lane__head").With(Ui.Row(name, mute, solo,
                new StudioButton(Icon.Remove, "", "Delete this stem from every segment", () => Edit("Delete Stem", () => { track.stems.RemoveAt(stem); foreach (KlangMusicTrackSO.Segment s in track.segments) if (stem < s.clips.Count) s.clips.RemoveAt(stem); }), "klang-button--quiet").Class("klang-button--small")), field), view);
        }

        private void SetClip(KlangMusicTrackSO.Segment segment, int stem, AudioClip? clip) => Edit("Set Stem Clip", () => { while (segment.clips.Count <= stem) segment.clips.Add(null); segment.clips[stem] = clip; });

        private void ShowClips()
        {
            if (Track == null || _segment >= Track.segments.Count) return;
            KlangMusicTrackSO.Segment segment = Track.segments[_segment];
            for (int i = 0; i < _clips.Count; i++) _clips[i].Show(Track, segment, i < segment.clips.Count ? segment.clips[i] : null);
        }

        private (StudioButton, StudioButton) MuteSolo(KlangMusicTrackSO track, string stem)
        {
            StudioButton mute = new StudioButton(null, "M", "Mute, for listening only", () => Session.SetStemMute(track, stem, !Session.IsStemMuted(stem)), "klang-button--mute") { name = "stem-mute" }.Class("klang-button--small"),
                solo = new StudioButton(null, "S", "Solo, for listening only", () => Session.SetStemSolo(track, stem, !Session.IsStemSoloed(stem)), "klang-button--solo") { name = "stem-solo" }.Class("klang-button--small");
            _stemButtons.Add((stem, mute, solo));
            return (mute, solo);
        }

        // ---- stem mix, changes, stingers ----

        private VisualElement StemMix(KlangMusicTrackSO track)
        {
            VisualElement panel = Ui.Panel("Stem mix", out VisualElement body).Class("klang-stem-mix");
            VisualElement stems = new VisualElement().Class("klang-stems");
            for (int i = 0; i < track.stems.Count; i++)
            {
                int index = i;
                KlangMusicTrackSO.Stem stem = track.stems[i];
                Label gain = Ui.Number(MixerGraph.Format(stem.gainDb), "klang-strip__gain");
                var fader = new Fader { name = "stem-fader-" + i };
                fader.SetWithoutNotify(stem.gainDb);
                fader.Changed += db => { Set("stems.Array.data[" + index + "].gainDb", db); gain.Set(MixerGraph.Format(db)); Session.SendStems(track); };
                (StudioButton mute, StudioButton solo) = MuteSolo(track, stem.name);
                stems.Add(new VisualElement().Class("klang-stem").With(Ui.Text(stem.name, "klang-strip__name"), fader, gain, new VisualElement().Class("klang-strip__buttons").With(mute, solo)));
            }
            if (track.stems.Count == 0) stems.Add(Ui.Text("No stems yet.", "klang-dim"));
            body.Add(stems);
            return panel;
        }

        private void ShowStemStates()
        {
            foreach ((string stem, StudioButton mute, StudioButton solo) in _stemButtons) { mute.IsOn = Session.IsStemMuted(stem); solo.IsOn = Session.IsStemSoloed(stem); }
            for (int i = 0; Track != null && i < _clips.Count && i < Track.stems.Count; i++) _clips[i].Audible = Session.IsStemAudible(Track.stems[i].name);
        }

        private VisualElement Transitions(KlangMusicTrackSO track)
        {
            VisualElement panel = Ui.Panel("Transitions", out VisualElement body, new StudioButton(Icon.Plus, "Rule", "Add a rule", () => Edit("Add Rule", () => track.transitions.Add(new KlangMusicTrackSO.Transition { from = "", to = track.segments.Count > 0 ? track.segments[0].name : "", at = KlangQuantize.NextBar })), "klang-button--quiet") { name = "add-rule" });
            panel.style.flexGrow = 1.6f;
            var names = new List<string>();
            foreach (KlangMusicTrackSO.Segment s in track.segments) if (!string.IsNullOrEmpty(s.name) && !names.Contains(s.name)) names.Add(s.name);
            if (names.Count > 0)
            {
                string first = names[(_segment + 1) % names.Count];
                var to = new PopupField<string>("Go to", names, first) { name = "go-to", tooltip = "The segment the buttons below change to" };
                to.labelElement.style.minWidth = 44;
                VisualElement buttons = new VisualElement().Class("klang-quantize");
                foreach ((string text, KlangQuantize at, string tip) in new[] { ("Immediate", KlangQuantize.Immediate, "Change now"), ("Next beat", KlangQuantize.NextBeat, "Change on the next beat"), ("Next bar", KlangQuantize.NextBar, "Change on the next bar line"), ("Next marker", KlangQuantize.NextMarker, "Change at the next exit bar of the current segment") })
                    buttons.Add(new StudioButton(null, text, tip, () => TransitionTo(track.segments.FindIndex(s => s.name == to.value), at)) { name = "go-" + at });
                body.With(to, buttons);
            }
            var rules = new ScrollView { horizontalScrollerVisibility = ScrollerVisibility.Hidden }.Class("klang-grow");
            rules.style.marginTop = 4;
            names.Insert(0, "");
            for (int i = 0; i < track.transitions.Count; i++)
            {
                int index = i;
                KlangMusicTrackSO.Transition rule = track.transitions[i];
                string path = "transitions.Array.data[" + i + "].";
                var at = new EnumField(rule.at) { tooltip = "When" };
                at.RegisterValueChangedCallback(e => StudioAssets.Set(track, path + "at", (int)(KlangQuantize)e.newValue));
                var fade = new ValueBar("", 0f, 8f, 0f, Units.Seconds, compact: true) { tooltip = "Crossfade time" };
                fade.SetWithoutNotify(rule.fadeSeconds);
                fade.Changed += v => Set(path + "fadeSeconds", v);
                var keep = new StudioButton(null, "=", "Enter at the same bar and beat", () => Edit("Keep Position", () => { KlangMusicTrackSO.Transition t = track.transitions[index]; t.keepPosition = !t.keepPosition; track.transitions[index] = t; })) { IsOn = rule.keepPosition }.Class("klang-button--small");
                bool bridged = !string.IsNullOrEmpty(rule.via);
                var via = new StudioButton(null, "via", bridged ? "Plays " + rule.via + " once on the way" : "Play another segment once on the way", () => ShowBridgeMenu(track, index)) { IsOn = bridged }.Class("klang-button--small");
                VisualElement row = new VisualElement().Class("klang-rule").With(Name(rule.from, "from"), Ui.Text("→"), Name(rule.to, "to"), at, fade, keep, via,
                    new StudioButton(Icon.Remove, "", "Delete this rule", () => Edit("Delete Rule", () => track.transitions.RemoveAt(index)), "klang-button--quiet").Class("klang-button--small"));
                _rules.Add(row);
                rules.Add(row);

                VisualElement Name(string value, string field)
                {
                    var choices = new List<string>(names);
                    if (!choices.Contains(value ?? "")) choices.Add(value ?? "");
                    var popup = new PopupField<string>(choices, value ?? "", static v => v.Length > 0 ? v : "Any", static v => v.Length > 0 ? v : "Any") { tooltip = field == "from" ? "Leaving this segment" : "Entering this segment" };
                    popup.RegisterValueChangedCallback(e => StudioAssets.Set(track, path + field, e.newValue));
                    return popup;
                }
            }
            if (track.transitions.Count == 0) rules.Add(Ui.Text("Without a rule a segment changes on the next bar, without a fade.", "klang-dim", "klang-wrap"));
            body.Add(rules);
            return panel;
        }

        private void ShowBridgeMenu(KlangMusicTrackSO track, int index)
        {
            KlangMusicTrackSO.Transition rule = track.transitions[index];
            var menu = new GenericMenu();
            menu.AddItem(new GUIContent("Direct"), string.IsNullOrEmpty(rule.via), () => SetBridge(""));
            menu.AddSeparator("");
            foreach (KlangMusicTrackSO.Segment segment in track.segments)
            {
                string name = segment.name;
                if (name.Length > 0 && name != rule.from && name != rule.to) menu.AddItem(new GUIContent(name.Replace('/', ' ')), rule.via == name, () => SetBridge(name));
            }
            menu.ShowAsContext();

            void SetBridge(string name) { StudioAssets.Set(track, "transitions.Array.data[" + index + "].via", name); Refresh(); }
        }

        private VisualElement Stingers(KlangMusicTrackSO track)
        {
            VisualElement panel = Ui.Panel("Stingers", out VisualElement body);
            var list = new ScrollView().Class("klang-grow");
            for (int i = 0; i < track.stingers.Count; i++)
            {
                int index = i;
                KlangMusicTrackSO.Stinger stinger = track.stingers[i];
                string path = "stingers.Array.data[" + i + "].";
                var play = new StudioButton(Icon.Play, stinger.name, stinger.clip != null ? "Play " + stinger.clip.name : "This stinger has no clip", () =>
                {
                    KlangResult result = Session.PlayStinger(track, stinger.name, track.stingers[index].at);
                    _message.text = result.IsOk ? "" : result.Error.ToString();
                }) { name = "stinger-" + i };
                play.AddToClassList("klang-stinger__play");
                play.SetEnabled(stinger.clip != null);
                var at = new EnumField(stinger.at) { tooltip = "When it starts" };
                at.RegisterValueChangedCallback(e => StudioAssets.Set(track, path + "at", (int)(KlangQuantize)e.newValue));
                var duck = new ValueBar("", -24f, 0f, 0f, Units.Decibels, 0f, compact: true) { tooltip = "How far the music goes down under it" };
                duck.SetWithoutNotify(stinger.duckDb);
                duck.Changed += v => Set(path + "duckDb", v);
                list.Add(new VisualElement().Class("klang-rule", "klang-stinger").With(play, at, duck, new StudioButton(Icon.Remove, "", "Delete this stinger", () => Edit("Delete Stinger", () => track.stingers.RemoveAt(index)), "klang-button--quiet").Class("klang-button--small")));
            }
            VisualElement drop = new VisualElement().Class("klang-drop").With(Ui.Text(track.stingers.Count == 0 ? "Drop a clip here to add a stinger" : "Drop clips to add stingers"));
            ClipDrop.Register(drop, clips => Edit("Add Stinger", () => { foreach (AudioClip c in clips) track.stingers.Add(new KlangMusicTrackSO.Stinger { name = c.name, clip = c, at = KlangQuantize.NextBeat }); }));
            body.With(list, drop);
            return panel;
        }

        // ---- playback ----

        /// <summary>This tab is not about the connected game: it goes on with the preview.</summary>
        public override bool CanAudition => true;

        public override bool Audition() => Start(_segment);

        public override bool Cancel()
        {
            if (Queued.Length == 0) return false;
            Session.CancelTransition(Track != null && _playing >= 0 ? Track.segments[_playing].name : "");
            _queued = "";
            ShowPlayback();
            return true;
        }

        public override void Tick(double now) => ShowPlayback();

        private void ShowPlayback()
        {
            if (Track == null) return;
            KlangMusicPosition at = default;
            bool playing = Session.Music != null && Session.Music.TryReadPosition(out at);
            int index = playing ? Track.segments.FindIndex(s => KlangId.From(s.name) == at.Segment) : -1;
            if (index != _playing)
            {
                _playing = index;
                if (index >= 0 && Track.segments[index].name == _queued) _queued = "";
                if (index >= 0) ShowSegment(index);
            }
            if (!playing) _queued = "";
            int beats = Mathf.Max(1, Track.beatsPerBar);
            _position.Set(index >= 0 ? (at.Bar + 1) + "." + (at.Beat + 1) : "-.-");
            _dots.Show(beats, index >= 0 ? at.Beat : -1, at.BeatPhase);

            string queued = Queued;
            _queue.EnableInClassList("klang-on", queued.Length > 0);
            _cancel.Show(queued.Length > 0);
            _queueText.Set(queued.Length > 0 ? "Next: " + queued + " in " + BeatsLeft(at, beats).ToString("0.0", CultureInfo.InvariantCulture) + " beats   " : index >= 0 ? "Playing " + Track.segments[index].name + "   " : "Stopped   ");
            for (int i = 0; i < _segmentRows.Count && i < Track.segments.Count; i++)
            {
                bool next = queued.Length > 0 && Track.segments[i].name == queued;
                _segmentRows[i].EnableInClassList("klang-on", i == index || index < 0 && i == _segment);
                _segmentRows[i].EnableInClassList("klang-segment--queued", next);
                _segmentRows[i].style.opacity = next ? 1f - 0.45f * at.BeatPhase : 1f; // Pulses on each beat.
            }
            for (int i = 0; i < _rules.Count && i < Track.transitions.Count; i++)
            {
                KlangMusicTrackSO.Transition rule = Track.transitions[i];
                bool active = queued.Length > 0 && index >= 0 && MusicMath.FindRule(Track, Track.segments[index].name, queued) is { } best && best.from == rule.from && best.to == rule.to;
                _rules[i].EnableInClassList("klang-on", active);
            }

            bool shown = index >= 0 && index == _segment && _clips.Count > 0 && _lanes != null;
            _playhead.Show(shown);
            if (!shown) return;
            Rect grid = _clips[0].ChangeCoordinatesTo(_lanes!, _clips[0].contentRect);
            if (float.IsNaN(grid.width)) return;
            Rect last = _clips[_clips.Count - 1].ChangeCoordinatesTo(_lanes!, _clips[_clips.Count - 1].contentRect);
            _playhead.style.top = 32f;
            _playhead.style.height = Mathf.Min(last.yMax, _lanes!.layout.height) - 32f;
            _playhead.style.left = grid.xMin + grid.width * Mathf.Clamp01((at.Bar * beats + at.Beat + at.BeatPhase) / (Mathf.Max(1, Track.segments[index].bars) * beats));
        }

        private float BeatsLeft(in KlangMusicPosition at, int beats)
        {
            if (Session.PlaysOnPreview) return Session.Preview.Music.PendingBeats;
            return _queuedAt == KlangQuantize.NextBeat ? 1f - at.BeatPhase : _queuedAt == KlangQuantize.Immediate ? 0f : beats - at.Beat - at.BeatPhase;
        }
    }
}
