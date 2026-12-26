#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Tab 5: what the engine costs, what it plays, whether it is healthy, and how sound travels in the open scene.</summary>
    internal sealed class ProfilerTab : StudioTab, IDisposable
    {
        private sealed class Health { public StudioIcon Icon = null!; public Label Text = null!; }

        private readonly StatsHistory _history = new StatsHistory();
        private readonly StatsRecorder _recorder = new StatsRecorder();
        private readonly CpuGraph _graph;
        private readonly VoiceBar _bar = new VoiceBar();
        private readonly VoiceTable _table;
        private readonly AcousticPanel _acoustics;
        private readonly Label _p50, _p95, _p99, _peak, _real, _virtual, _native, _samples, _source = Ui.Text("", "klang-caption", "klang-ellipsis"), _saved = Ui.Text("", "klang-dim", "klang-ellipsis");
        private readonly Health _gc, _sanitized, _stolen, _rejected, _underruns;
        private readonly StudioButton _record, _reveal;
        private readonly Dictionary<ulong, string> _names = new Dictionary<ulong, string>();
        private readonly List<(string, Vector3)> _positions = new List<(string, Vector3)>();
        private string _file = "";
        private double _nextText;

        public ProfilerTab(StudioSession session, StudioState state) : base(session, state)
        {
            VisualElement cpu = Ui.Panel("Block time, µs", out VisualElement cpuBody, _source).Class("klang-profiler__cpu"), side = new VisualElement().Class("klang-profiler__side");
            VisualElement figures = Ui.Row();
            _p50 = Ui.Stat(figures, "p50", "Half of all blocks were faster"); _p95 = Ui.Stat(figures, "p95"); _p99 = Ui.Stat(figures, "p99"); _peak = Ui.Stat(figures, "peak", "The slowest block. The percentiles sample 60 blocks a second, so a rare spike may show only here");
            _record = new StudioButton(Icon.Record, "Record 60s JSON", "Record statistics and commands for a bug report", ToggleRecording) { name = "record" };
            _reveal = new StudioButton(null, "Show file", "Open the folder of the last recording", () => EditorUtility.RevealInFinder(_file), "klang-button--quiet") { name = "reveal" };
            _reveal.Show(false);
            figures.With(Ui.Spacer(), _saved, _reveal, _record);
            cpuBody.With(figures, _graph = new CpuGraph(_history));

            VisualElement voices = Ui.Panel("Voices", out VisualElement voiceBody), memory = Ui.Panel("Memory", out VisualElement memoryBody);
            VisualElement counts = Ui.Row(), sizes = Ui.Row();
            _real = Ui.Stat(counts, "real, rendered"); _virtual = Ui.Stat(counts, "virtual, position only");
            voiceBody.With(counts, _bar);
            _native = Ui.Stat(sizes, "native engine"); _samples = Ui.Stat(sizes, "samples in RAM");
            foreach (Label size in new[] { _native, _samples }) size.parent.style.minWidth = 110;
            memoryBody.Add(sizes);
            side.With(voices, memory);

            VisualElement health = new VisualElement { name = "health" }.Class("klang-profiler__health");
            _gc = Add("Whether a garbage collection can interrupt sound"); _sanitized = Add("Samples that were NaN or infinite and were replaced by silence"); _stolen = Add("Voices ended early to make room for others");
            _rejected = Add("Commands the engine refused: a full queue or invalid values"); _underruns = Add("Voice-chat blocks that arrived too late");

            _table = new VoiceTable(NameOf);
            VisualElement list = Ui.Panel("Active voices", out VisualElement listBody).Class("klang-panel--fill", "klang-panel--flush", "klang-grow");
            listBody.Add(_table);
            _acoustics = new AcousticPanel(state);
            this.With(new VisualElement().Class("klang-profiler").With(new VisualElement().Class("klang-profiler__top").With(cpu, side), health, new VisualElement().Class("klang-profiler__bottom").With(list, _acoustics)));
            session.BackendChanged += OnBackend;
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

        public void Dispose() { Session.BackendChanged -= OnBackend; _acoustics.Release(); }
        public override void Shown() => _acoustics.SetVisible(true);
        public override void Hidden() => _acoustics.SetVisible(false);
        private void OnBackend() => _history.Clear(); // Another engine, another baseline.

        public override void Refresh()
        {
            _names.Clear();
            foreach (KlangEventSO asset in StudioAssets.FindAll<KlangEventSO>()) if (asset.Id.IsValid) _names[asset.Id.Value] = asset.Key;
            foreach (KlangMaterialMatrixSO asset in StudioAssets.FindAll<KlangMaterialMatrixSO>()) if (asset.Id.IsValid) _names[asset.Id.Value] = asset.Key + " (impact)";
        }

        private string NameOf(KlangId id) => !id.IsValid ? "Impact" : _names.TryGetValue(id.Value, out string? name) ? name : id.ToString();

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
                _graph.MarkDirtyRepaint();
            }
            _bar.Show(stats.RealVoices, stats.VirtualVoices);
            if (now < _nextText) return;
            _nextText = now + 0.1;
            ShowFigures(stats, any);

            _table.Read(Session.Telemetry, _acoustics.Probe.Listener);
            _positions.Clear();
            foreach (KlangVoiceInfo voice in _table.Voices) if (VoiceTable.HasPosition(voice)) _positions.Add((NameOf(voice.Event), voice.Position));
            _acoustics.Tick(now, _positions);
        }

        private void ShowFigures(in KlangEngineStats stats, bool any)
        {
            _history.Summarize(stats.BlockMicrosPeak);
            _p50.Set(Units.Micros(_history.P50)); _p95.Set(Units.Micros(_history.P95)); _p99.Set(Units.Micros(_history.P99)); _peak.Set(Units.Micros(_history.Peak));
            _peak.EnableInClassList("klang-hot-text", _history.Peak > StatsHistory.BudgetMicros);
            float block = stats.SampleRate > 0 ? 1e6f * stats.BlockFrames / stats.SampleRate : 0f;
            _source.Set(!any ? "No telemetry" : (Session.UsesPreview ? "C# preview, not the engine's cost.  " : "") + "One block lasts " + Units.Micros(block) + " µs  ");
            _real.Set(stats.RealVoices.ToString(CultureInfo.InvariantCulture));
            _virtual.Set(stats.VirtualVoices.ToString(CultureInfo.InvariantCulture));
            _native.Set(stats.NativeBytes > 0 ? Units.Bytes(stats.NativeBytes) : Session.UsesPreview ? "not running" : "0 B");
            _samples.Set(Units.Bytes(stats.SampleBytes));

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
