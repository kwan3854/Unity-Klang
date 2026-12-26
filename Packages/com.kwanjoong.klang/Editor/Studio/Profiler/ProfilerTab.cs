#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using Klang.Native;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Tab 5: what the engine costs, what it plays and why not, how loud it is, whether it is healthy, and how sound travels
    /// in the open scene. It shows the engine of this Editor or the connected game.
    /// </summary>
    internal sealed class ProfilerTab : StudioTab, IDisposable
    {
        private sealed class Health { public StudioIcon Icon = null!; public Label Text = null!; }

        private readonly StatsHistory _history = new StatsHistory();
        private readonly StatsRecorder _recorder = new StatsRecorder();
        private readonly LiveHistory _live = new LiveHistory();
        private readonly CpuGraph _graph;
        private readonly StageView _stages;
        private readonly LoudnessTrace _loudness;
        private readonly VoiceLog _log;
        private readonly VoiceBar _bar = new VoiceBar();
        private readonly VoiceTable _table;
        private readonly AcousticPanel _acoustics;
        private readonly Label _p50, _p95, _p99, _peak, _real, _virtual, _native, _samples, _momentary, _shortTerm, _integrated, _truePeak, _source = Ui.Text("", "klang-caption", "klang-ellipsis"), _saved = Ui.Text("", "klang-dim", "klang-ellipsis");
        private readonly Health _gc, _sanitized, _stolen, _rejected, _underruns;
        private readonly StudioButton _record, _reveal, _showStages, _fit;
        private readonly Dictionary<ulong, string> _names = new Dictionary<ulong, string>();
        private readonly List<(string, Vector3)> _positions = new List<(string, Vector3)>();
        private string _file = "";
        private double _nextText;
        private int _revision = -1;
        private bool _visible;
        private ILiveSource? _watched;

        public ProfilerTab(StudioSession session, StudioState state) : base(session, state)
        {
            _showStages = new StudioButton(null, "Stages", "What the time goes to, over the last 20 seconds. Off: the whole block over the last minute", () => { State.showStages = !State.showStages; ShowGraphs(); }, "klang-button--quiet") { name = "stages" };
            _fit = new StudioButton(null, "Fit", "Show the stages as large as possible instead of against the budget", () => { _stages!.IsFitted = !_stages.IsFitted; ShowGraphs(); }, "klang-button--quiet") { name = "fit" };
            VisualElement cpu = Ui.Panel("Block time, µs", out VisualElement cpuBody, _source, _fit, _showStages).Class("klang-profiler__cpu"), side = new VisualElement().Class("klang-profiler__side");
            VisualElement figures = Ui.Row();
            _p50 = Ui.Stat(figures, "p50", "Half of all blocks were faster"); _p95 = Ui.Stat(figures, "p95"); _p99 = Ui.Stat(figures, "p99"); _peak = Ui.Stat(figures, "peak", "The slowest block. The percentiles sample 60 blocks a second, so a rare spike may show only here");
            _record = new StudioButton(Icon.Record, "Record 60s JSON", "Record statistics and commands for a bug report", ToggleRecording) { name = "record" };
            _reveal = new StudioButton(null, "Show file", "Open the folder of the last recording", () => EditorUtility.RevealInFinder(_file), "klang-button--quiet") { name = "reveal" };
            _reveal.Show(false);
            figures.With(Ui.Spacer(), _saved, _reveal, _record);
            cpuBody.With(figures, _graph = new CpuGraph(_history), _stages = new StageView(_live));

            VisualElement voices = Ui.Panel("Voices", out VisualElement voiceBody), memory = Ui.Panel("Memory", out VisualElement memoryBody);
            VisualElement counts = Ui.Row(), sizes = Ui.Row();
            _real = Ui.Stat(counts, "real, rendered"); _virtual = Ui.Stat(counts, "virtual, position only");
            voiceBody.With(counts, _bar);
            _native = Ui.Stat(sizes, "native engine"); _samples = Ui.Stat(sizes, "samples in RAM");
            foreach (Label size in new[] { _native, _samples }) size.parent.style.minWidth = 92;
            memoryBody.Add(sizes);
            VisualElement loudness = Ui.Panel("Loudness", out VisualElement loudnessBody), levels = Ui.Row();
            _momentary = Ui.Stat(levels, "momentary, LUFS", "The last 400 ms"); _shortTerm = Ui.Stat(levels, "short-term, LUFS", "The last 3 s");
            _integrated = Ui.Stat(levels, "integrated, LUFS", "Since the engine started, without silence"); _truePeak = Ui.Stat(levels, "true peak, dBTP", "The highest since the engine started. The limiter holds it at or below -0.3");
            loudnessBody.With(levels, _loudness = new LoudnessTrace(_live));
            side.With(new VisualElement().Class("klang-profiler__pair").With(voices, memory), loudness);

            VisualElement health = new VisualElement { name = "health" }.Class("klang-profiler__health");
            _gc = Add("Whether a garbage collection can interrupt sound"); _sanitized = Add("Samples that were NaN or infinite and were replaced by silence"); _stolen = Add("Voices that lost their place to others: they ended early, or are silent until there is room again");
            _rejected = Add("Commands the engine refused: a full queue or invalid values"); _underruns = Add("Voice-chat blocks that arrived too late");

            _table = new VoiceTable(NameOf);
            VisualElement list = Ui.Panel("Active voices", out VisualElement listBody).Class("klang-panel--fill", "klang-panel--flush", "klang-grow");
            listBody.Add(_table);
            _table.Chosen += ChooseVoice;
            _log = new VoiceLog(NameOf);
            VisualElement log = Ui.Panel("Stolen and refused", out VisualElement logBody, new StudioButton(null, "Clear", "Empty the list", () => { Session.Live?.Data.ClearLog(); _nextText = 0; }, "klang-button--quiet") { name = "clear-log" }).Class("klang-panel--flush", "klang-profiler__log");
            logBody.Add(_log);
            _acoustics = new AcousticPanel(state);
            this.With(new VisualElement().Class("klang-profiler").With(new VisualElement().Class("klang-profiler__top").With(cpu, side), health, new VisualElement().Class("klang-profiler__bottom").With(new VisualElement().Class("klang-profiler__voices").With(list, log), _acoustics)));
            session.BackendChanged += OnBackend;
            ShowGraphs();
            Refresh();

            Health Add(string tip)
            {
                var item = new Health { Icon = new StudioIcon(Icon.Check), Text = Ui.Text("") };
                health.Add(new VisualElement { tooltip = tip }.Class("klang-health").With(item.Icon, item.Text));
                return item;
            }
        }

        public StatsHistory History => _history;
        public StatsRecorder Recorder => _recorder;
        public VoiceTable Table => _table;
        public AcousticPanel Acoustics => _acoustics;
        public string GcText => _gc.Text.text;
        public LiveHistory Live => _live;
        public VoiceLog Log => _log;

        public void Dispose() { Session.BackendChanged -= OnBackend; Watch(null); _acoustics.Release(); }
        public override void Shown() { _visible = true; Watch(Session.Live); _acoustics.SetVisible(true); }
        public override void Hidden() { _visible = false; Watch(null); _acoustics.SetVisible(false); }

        /// <summary>Another engine, another baseline.</summary>
        private void OnBackend()
        {
            _history.Clear();
            _live.Clear();
            if (_visible) Watch(Session.Live);
            ShowGraphs();
        }

        /// <summary>Stage times and voice records are measured only while this tab is open.</summary>
        private void Watch(ILiveSource? source)
        {
            if (!ReferenceEquals(_watched, source)) _watched?.Watch(false);
            _watched = source;
            _watched?.Watch(true);
            _revision = _watched?.Data.StatsRevision ?? -1;
            _acoustics.Live = _watched?.Data;
        }

        private void ShowGraphs()
        {
            bool has = Session.Live != null, stages = has && State.showStages;
            _showStages.SetEnabled(has);
            _showStages.IsOn = stages;
            _fit.Show(stages);
            _fit.IsOn = _stages.IsFitted;
            _stages.Show(stages);
            _graph.Show(!stages);
            _loudness.Show(has); // the preview has no history of it
        }

        private void ChooseVoice()
        {
            ulong voice = 0;
            if (Session.Live is { } live && _table.Selected.IsAssigned && live.Data.TryFind(_table.Selected, out NativeVoiceRecord record)) voice = record.voice;
            Session.Live?.Select(voice);
        }

        public override void Refresh()
        {
            _names.Clear();
            foreach (KlangEventSO asset in StudioAssets.FindAll<KlangEventSO>()) if (asset.Id.IsValid) _names[asset.Id.Value] = asset.Key;
            foreach (KlangMaterialMatrixSO asset in StudioAssets.FindAll<KlangMaterialMatrixSO>()) if (asset.Id.IsValid) _names[asset.Id.Value] = asset.Key + " (impact)";
        }

        /// <summary>The game knows its own names best: this project may have moved on since the build.</summary>
        private string NameOf(KlangId id) => !id.IsValid ? "Impact" : Session.Engine is RemoteEngine game && game.Names.TryGetValue(id.Value, out string? theirs) ? theirs : _names.TryGetValue(id.Value, out string? name) ? name : id.ToString();

        /// <summary>Space plays the open event, or a strike when none is open.</summary>
        public override bool Audition()
        {
            if (State.openEvent != null && Session.PlayEvent(State.openEvent, new Dictionary<string, float> { ["Velocity"] = 0.6f }).IsOk) return true;
            return Session.Strike(State.matrix, new KlangImpact((KlangMaterialKind)State.striker, (KlangMaterialKind)State.target, Vector3.zero, State.strikeSpeed, PreviewMaterial.Of((KlangMaterialKind)State.target).ReferenceMassKg)).IsOk;
        }

        private void ToggleRecording()
        {
            if (_recorder.IsRecording) SaveRecording(); else { _recorder.Start(Session.Now); _saved.Set(""); _reveal.Show(false); }
        }

        private void SaveRecording()
        {
            string json = _recorder.Finish(Session.BackendLabel, Session.Log);
            _file = StatsRecorder.Save(json, DateTime.Now);
            _saved.Set("Saved in Logs/Klang");
            _reveal.Show(true);
            _record.Text = "Record 60s JSON";
            _record.IsOn = false;
        }

        public override void Tick(double now)
        {
            KlangEngineStats stats = default;
            bool any = Session.Telemetry != null && Session.Telemetry.TryReadStats(out stats);
            if (any)
            {
                _history.Add(stats);
                if (_recorder.Add(stats, now)) SaveRecording();
                if (_graph.IsShown()) _graph.MarkDirtyRepaint();
            }

            LiveData? live = Session.Live?.Data;
            if (live != null && live.HasStats && live.StatsRevision != _revision)
            {
                _revision = live.StatsRevision;
                _live.Add(live, now);
                if (_stages.IsShown()) _stages.Changed();
                _loudness.MarkDirtyRepaint();
            }

            _bar.Show(stats.RealVoices, stats.VirtualVoices);
            if (now < _nextText) return;
            _nextText = now + 0.1;
            ShowFigures(stats, any);

            _table.Read(Session.Telemetry, _acoustics.Probe.Listener, live);
            _log.Show(live, now);
            if (_stages.IsShown()) _stages.ShowValues();
            ShowLoudness(live);
            _positions.Clear();
            foreach (KlangVoiceInfo voice in _table.Voices) if (VoiceTable.HasPosition(voice)) _positions.Add((NameOf(voice.Event), voice.Position));
            _acoustics.Tick(now, _positions);
        }

        private void ShowLoudness(LiveData? live)
        {
            KlangBusMeter meter = default;
            bool any = live != null && live.HasStats;
            if (any)
            {
                meter.LufsMomentary = live!.Telemetry.lufs_momentary; meter.LufsShortTerm = live.Telemetry.lufs_short_term; meter.LufsIntegrated = live.Telemetry.lufs_integrated;
            }
            else any = Session.Mixer != null && Session.Mixer.TryReadMeter(KlangBusKind.Master, out meter);
            float peak = live != null && live.HasStats ? live.Telemetry.true_peak_db : any ? PreviewMath.ToDb(Mathf.Max(meter.TruePeakL, meter.TruePeakR)) : -200f;
            _momentary.Set(Level(meter.LufsMomentary)); _shortTerm.Set(Level(meter.LufsShortTerm)); _integrated.Set(Level(meter.LufsIntegrated)); _truePeak.Set(Level(peak));
            _truePeak.EnableInClassList("klang-hot-text", any && peak > -0.25f);

            string Level(float value) => any && value > -70f && value < 100f ? value.ToString("0.0", CultureInfo.InvariantCulture) : "-";
        }

        private void ShowFigures(in KlangEngineStats stats, bool any)
        {
            _history.Summarize(stats.BlockMicrosPeak);
            _p50.Set(Units.Micros(_history.P50)); _p95.Set(Units.Micros(_history.P95)); _p99.Set(Units.Micros(_history.P99)); _peak.Set(Units.Micros(_history.Peak));
            _peak.EnableInClassList("klang-hot-text", _history.Peak > StatsHistory.BudgetMicros);
            float block = stats.SampleRate > 0 ? 1e6f * stats.BlockFrames / stats.SampleRate : 0f;
            _source.Set(!any ? "No telemetry" : (Session.UsesPreview ? "C# preview, not the engine's cost.  " : Session.IsRemote ? "On " + Session.Link.DeviceName + ".  " : "") + "One block lasts " + Units.Micros(block) + " µs  ");
            _real.Set(stats.RealVoices.ToString(CultureInfo.InvariantCulture));
            _virtual.Set(stats.VirtualVoices.ToString(CultureInfo.InvariantCulture));
            _native.Set(stats.NativeBytes > 0 ? Units.Bytes(stats.NativeBytes) : Session.UsesPreview ? "not running" : Session.IsRemote ? "-" : "0 B");
            _samples.Set(stats.SampleBytes > 0 || !Session.IsRemote ? Units.Bytes(stats.SampleBytes) : "-"); // a game that reports nothing is not one that needs nothing

            (string text, string style, Icon icon, string tooltip) = StudioTopBar.GcStatus(stats, Session.UsesPreview);
            _gc.Text.Set(text);
            _gc.Text.parent.tooltip = tooltip;
            Mark(_gc, icon, style == "klang-badge--safe" ? "klang-safe-text" : style == "klang-badge--hot" ? "klang-hot-text" : "");
            Count(_sanitized, "Sanitized", stats.SanitizedSamples, "klang-hot-text"); Count(_stolen, "Stolen", stats.VoicesStolen, "klang-warm-text");
            Count(_rejected, "Rejected", stats.CommandsRejected, "klang-warm-text"); Count(_underruns, "Underruns", stats.PcmUnderruns, "klang-warm-text");
            if (_recorder.IsRecording) { _record.Text = "Stop and save, " + _recorder.Elapsed.ToString("0", CultureInfo.InvariantCulture) + " s"; _record.IsOn = true; }

            static void Count(Health item, string name, long value, string style)
            {
                item.Text.Set(name + " " + value.ToString("#,0", CultureInfo.InvariantCulture));
                Mark(item, value > 0 ? Icon.Warning : Icon.Check, value > 0 ? style : "klang-safe-text");
            }

            static void Mark(Health item, Icon icon, string style)
            {
                item.Icon.Shape = icon;
                foreach (string name in new[] { "klang-safe-text", "klang-warm-text", "klang-hot-text" }) item.Icon.EnableInClassList(name, name == style);
            }
        }
    }
}
