#nullable enable
using System;
using System.Collections.Generic;
using System.Linq;
using Klang.Authoring;
using Klang.Editor.Studio;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;
using Is = NUnit.Framework.Is;

namespace Klang.Tests
{
    /// <summary>A scripted engine that also reports stage times, voice records and events, like the native one.</summary>
    internal sealed class FakeLiveEngine : FakeEngine, ILiveSource
    {
        public LiveData Data { get; } = new LiveData();
        public bool IsWatched;
        public ulong Chosen;
        public void Watch(bool on) => IsWatched = on;
        public void Select(ulong voice) => Chosen = voice;
        public void Pump(double now) { }

        /// <summary>One report of statistics. Stage n takes n times <paramref name="micros"/>.</summary>
        public unsafe void Report(double now, float micros, Func<NativeEngineStats, NativeEngineStats>? change = null)
        {
            var stats = new NativeEngineStats();
            for (int i = 0; i < LiveData.Stages; i++) stats.stage_us[i] = micros * (i + 1);
            if (change != null) stats = change(stats);
            Data.SetStats(new NativeTelemetrySnapshot { lufs_momentary = -18f, lufs_short_term = -20f, lufs_integrated = -21f, true_peak_db = -1.5f }, stats, now);
        }

        public static unsafe NativeVoiceRecord Record(ulong voice, KlangHandle handle, KlangId source, Vector3 position, float audibilityDb = -6f, float hdrDb = -3f, float score = 100f, uint spatial = KlangAbi.KLANG_SPATIAL_HRTF, uint state = KlangAbi.KLANG_VOICE_STATE_REAL)
        {
            var record = new NativeVoiceRecord { voice = voice, user_data = handle.Raw, source = source.Value, bus = (uint)KlangBusKind.Sfx, audibility_db = audibilityDb, hdr_gain_db = hdrDb, score = score, spatial = spatial, state = state };
            record.position[0] = position.x; record.position[1] = position.y; record.position[2] = position.z;
            return record;
        }
    }

    /// <summary>What comes in from an engine or the network, before anything is drawn.</summary>
    public sealed class KlangV02StudioDataTests
    {
        private static readonly KlangId Hit = KlangId.From("Hit"), Wind = KlangId.From("Wind");

        private static NativeEvent Ended(uint reason, uint kind = KlangAbi.KLANG_EVENT_VOICE_ENDED) => new NativeEvent { kind = kind, detail = reason };

        [Test] public void TheLogSaysWhyAVoiceEnded_AndLeavesOutTheRest()
        {
            var data = new LiveData();
            foreach (uint plain in new[] { KlangAbi.KLANG_END_FINISHED, KlangAbi.KLANG_END_STOPPED }) data.AddEvent(Ended(plain), Hit, 1.0);
            data.AddEvent(Ended(KlangAbi.KLANG_END_STOLEN, KlangAbi.KLANG_EVENT_VOICE_STARTED), Hit, 1.0);
            Assert.That(data.Log, Is.Empty, "a sound that ends by itself or is stopped is no news");
            foreach (uint reason in new[] { KlangAbi.KLANG_END_STOLEN, KlangAbi.KLANG_END_REPLACED, KlangAbi.KLANG_END_INAUDIBLE, KlangAbi.KLANG_END_SOURCE_DESTROYED }) data.AddEvent(Ended(reason), Hit, 1.0);
            Assert.That(data.Log.Select(l => l.Text.Split(':')[0]), Is.EqualTo(new[] { "Stolen", "Replaced", "Ended", "Ended" }));
        }

        [Test] public void TheLogSaysWhyAVoiceLostItsPlace()
        {
            var data = new LiveData();
            var lost = new NativeEvent { kind = KlangAbi.KLANG_EVENT_VOICE_VIRTUALIZED, voice = 5 };
            data.SetVoices(new[] { FakeLiveEngine.Record(5, default, Hit, Vector3.one, audibilityDb: -80f) });
            data.AddEvent(lost, Hit, 1.0);
            data.SetVoices(new[] { FakeLiveEngine.Record(5, default, Hit, Vector3.one, audibilityDb: -80f, hdrDb: 0f, state: KlangAbi.KLANG_VOICE_STATE_VIRTUAL) });
            data.AddEvent(lost, Hit, 3.0);
            data.SetVoices(new[] { FakeLiveEngine.Record(5, default, Hit, Vector3.one, audibilityDb: -30f, hdrDb: 0f, state: KlangAbi.KLANG_VOICE_STATE_VIRTUAL) });
            data.AddEvent(lost, Hit, 5.0);
            Assert.That(data.Log.Select(l => l.Text.Substring("Silent for now: ".Length)), Is.EqualTo(new[] { "too quiet, or more important voices took its place", "too quiet to be heard", "more important voices took its place" }), "a record from before the event proves nothing");
        }

        [Test] public void TheLogCountsTheSameThing_AndStaysShort()
        {
            var data = new LiveData();
            for (int i = 0; i < 50; i++) data.AddEvent(Ended(KlangAbi.KLANG_END_STOLEN), Hit, 1.0 + i * 0.01);
            data.AddEvent(Ended(KlangAbi.KLANG_END_STOLEN), Wind, 1.6);
            Assert.That(data.Log.Select(l => l.Count), Is.EqualTo(new long[] { 50, 1 }), "one line for each event");
            data.AddEvent(Ended(KlangAbi.KLANG_END_STOLEN), Hit, 30.0);
            Assert.That(data.Log.Count, Is.EqualTo(3), "much later it is a new line");
            for (int i = 0; i < 1000; i++) data.AddEvent(Ended(KlangAbi.KLANG_END_STOLEN), Hit, 100.0 + i * 2.0);
            Assert.That(data.Log.Count, Is.EqualTo(LiveData.MaxLog));
        }

        [Test] public void RefusedStartsComeFromTheCounters_AndNotFromBeforeTheConnection()
        {
            var engine = new FakeLiveEngine();
            engine.Report(1.0, 1f, s => { s.instances_culled = 500; s.instances_rejected = 3; return s; });
            Assert.That(engine.Data.Log, Is.Empty, "what was refused before Studio looked is not listed");
            engine.Report(1.1, 1f, s => { s.instances_culled = 504; s.instances_rejected = 3; s.instances_cooldown = 1; return s; });
            Assert.That(engine.Data.Log.Select(l => (l.Count, l.IsRefusal)), Is.EqualTo(new[] { (4L, true), (1L, true) }));
            engine.Report(1.2, 1f);
            Assert.That(engine.Data.Log.Count, Is.EqualTo(2), "a game that starts again counts from 0");
        }

        [Test] public unsafe void BrokenNumbersDoNotGetThrough()
        {
            var data = new LiveData();
            NativeVoiceRecord bad = FakeLiveEngine.Record(1, default, Hit, new Vector3(1f, float.NaN, 0f), float.NaN, float.PositiveInfinity, float.NegativeInfinity);
            bad.distance_m = float.NaN; bad.bus = 4000000000u;
            data.SetVoices(new[] { bad });
            KlangVoiceInfo info = LiveData.ToInfo(data.Voices[0]);
            Assert.That((info.Position, info.Audibility, (int)info.Bus, data.Voices[0].hdr_gain_db, data.Voices[0].score), Is.EqualTo((Vector3.zero, 0f, 31, 0f, 0f)));
            data.SetVoices(new NativeVoiceRecord[LiveData.MaxVoices + 100]);
            Assert.That(data.VoiceCount, Is.EqualTo(LiveData.MaxVoices));

            var stats = new NativeEngineStats();
            stats.stage_us[0] = float.NaN; stats.stage_us[1] = -5f; stats.stage_us[2] = 1e30f; stats.stage_us[3] = 7f;
            data.SetStats(default, stats, 0.0);
            Assert.That(new[] { data.Stage(0), data.Stage(1), data.Stage(2), data.Stage(3) }, Is.EqualTo(new[] { 0f, 0f, 0f, 7f }));

            var path = new KlangLinkPath(); path.Path.portal_count = 5000;
            var lost = new KlangLinkPath(); lost.Path.points[4] = float.NaN;
            data.SetPaths(new[] { path, lost, new KlangLinkPath() });
            Assert.That(data.Paths.Count, Is.EqualTo(1));
            NativePortalDesc good = Portal(1, Vector3.zero, 0.5f), wide = Portal(2, Vector3.zero, 0.5f), open = Portal(3, Vector3.zero, 7f), far = Portal(4, new Vector3(float.NaN, 0f, 0f), 1f);
            wide.half_width_m = float.PositiveInfinity;
            data.SetPortals(new[] { good, wide, open, far });
            Assert.That(data.Portals.Select(p => p.id), Is.EqualTo(new[] { 1u }));
        }

        internal static unsafe NativePortalDesc Portal(uint id, Vector3 center, float openness)
        {
            var portal = new NativePortalDesc { id = id, half_width_m = 0.5f, half_height_m = 1f, openness = openness };
            for (int i = 0; i < 3; i++) { portal.center[i] = center[i]; portal.right[i] = i == 0 ? 1f : 0f; portal.up[i] = i == 1 ? 1f : 0f; }
            return portal;
        }

        [Test] public void AVoiceIsFoundByTheHandleOfItsSound()
        {
            var data = new LiveData();
            KlangHandle handle = KlangHandle.Create(3, 2, 7);
            data.SetVoices(new[] { FakeLiveEngine.Record(11, default, Hit, Vector3.one), FakeLiveEngine.Record(12, handle, Wind, Vector3.one), FakeLiveEngine.Record(13, handle, Wind, Vector3.one) });
            Assert.That(data.TryFind(handle, out NativeVoiceRecord record), Is.True);
            Assert.That(record.voice, Is.EqualTo(12UL), "the first voice of a sound is its loudest");
            Assert.That(data.TryFind(KlangHandle.Create(4, 1, 7), out _), Is.False);
            Assert.That(data.TryFind(LiveData.ToInfo(data.Voices[0]).Handle, out record) && record.voice == 11UL, "a voice without a sound is found by its own number");
        }

        [Test] public void TheHistoryKeepsTwentySeconds_AndItsColumnsKeepTheHighest()
        {
            var engine = new FakeLiveEngine();
            var history = new LiveHistory();
            for (int i = 0; i < 1500; i++) { engine.Report(i / 60.0, i == 1400 ? 10f : 1f); history.Add(engine.Data, i / 60.0); }
            Assert.That(history.Count, Is.EqualTo(LiveHistory.Capacity));
            Assert.That(history.Now - history.Time(0), Is.EqualTo(19.983).Within(0.001), "1,200 samples at 60 a second");
            Assert.That(history.Total(history.Count - 1), Is.EqualTo(36f), "1 + 2 + ... + 8");
            var best = new int[101];
            Assert.That(history.Columns(best, 100, out _), Is.EqualTo(101));
            Assert.That(best.Where(b => b >= 0).Max(b => history.Total(b)), Is.EqualTo(360f), "a single slow block is never averaged away");
            Assert.That(best.Skip(1).Take(99).All(b => b >= 0), Is.True, "no holes");
            history.Clear();
            Assert.That(history.Count, Is.Zero);
        }

        // ---- the secret and the build ----

        [TestCase("192.168.0.12", true, "192.168.0.12", 19276)]
        [TestCase(" 10.0.0.5 : 4000 ", false, "", 0)]
        [TestCase("10.0.0.5:4000", true, "10.0.0.5", 4000)]
        [TestCase("studio-mac.local", true, "studio-mac.local", 19276)]
        [TestCase("", false, "", 0)]
        [TestCase(":80", false, "", 0)]
        [TestCase("host:", false, "", 0)]
        [TestCase("host:0", false, "", 0)]
        [TestCase("host:65536", false, "", 0)]
        [TestCase("host:-1", false, "", 0)]
        [TestCase("two words", false, "", 0)]
        [TestCase("fe80::1", false, "", 0)]
        public void AnAddressIsAHostAndMaybeAPort(string text, bool ok, string host, int port)
        {
            Assert.That(StudioLink.TryParse(text, out string gotHost, out int gotPort), Is.EqualTo(ok));
            if (ok) Assert.That((gotHost, gotPort), Is.EqualTo((host, port)));
        }

        [Test] public void TheSecretIsAFileInUserSettings_AndNoAssetHoldsIt()
        {
            Assert.That(StudioSecret.DefaultPath, Does.StartWith("UserSettings/"));
            string before = StudioSecret.FilePath, folder = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "KlangStudioSecret" + Guid.NewGuid().ToString("N"));
            try
            {
                StudioSecret.FilePath = System.IO.Path.Combine(folder, "secret.txt");
                Assert.That(StudioSecret.Read(), Is.Empty);
                string made = StudioSecret.Generate(), other = StudioSecret.Generate();
                Assert.That(made, Has.Length.EqualTo(32).And.Not.EqualTo(other));
                Assert.That(KlangLinkSecret.IsStrong(made), Is.True);
                Assert.That(made.All(c => char.IsLetterOrDigit(c) || c == '-' || c == '_'), Is.True, "it can be typed into a command line");
                StudioSecret.Write("  " + made + "\n");
                Assert.That(StudioSecret.Read(), Is.EqualTo(made));
                StudioSecret.Write("");
                Assert.That(System.IO.File.Exists(StudioSecret.FilePath), Is.False);
            }
            finally { StudioSecret.FilePath = before; if (System.IO.Directory.Exists(folder)) System.IO.Directory.Delete(folder, true); }
        }

        [Test] public void OnlyADevelopmentBuildWithLiveLinkGetsTheSecret([Values] bool development, [Values] KlangLiveLinkMode mode, [Values("", "short", "a secret of 24 letters..")] string secret)
        {
            string? problem = LiveLinkBuild.Problem(development ? BuildOptions.Development : BuildOptions.None, mode, secret, out bool copy);
            Assert.That(copy, Is.EqualTo(development && mode != KlangLiveLinkMode.Off && secret.Length > 0));
            Assert.That(problem != null, Is.EqualTo(development && mode == KlangLiveLinkMode.Network && secret.Length < 24), "only a build that would stay closed is worth a warning");
            if (secret.Length > 0 && problem != null) Assert.That(problem, Does.Not.Contain(secret));
        }
    }

    /// <summary>The profiler with an engine that reports stage times and voice records.</summary>
    public sealed class KlangV02StudioProfilerTests
    {
        [SetUp] public void SetUp() => StudioStateStore.Persist = false;
        [TearDown] public void TearDown() => StudioStateStore.Persist = true;

        private static bool Shows(VisualElement root, string text) => root.Query<Label>().ToList().Exists(l => l.text == text);

        [Test] public void StagesAndVoicesAreMeasured_OnlyWhileTheTabIsOpen()
        {
            var engine = new FakeLiveEngine();
            using (var host = new StudioHost(5, engine))
            {
                Assert.That(engine.IsWatched, Is.True);
                host.Root.SelectTab(2);
                Assert.That(engine.IsWatched, Is.False);
                host.Root.SelectTab(4);
                Assert.That(engine.IsWatched, Is.True);
            }

            Assert.That(engine.IsWatched, Is.False, "also when the window closes");
        }

        [Test] public void EightStages_InTheOrderOfTheEngine_WithTheirValues()
        {
            Assert.That(StageView.Names.Select(n => n.Name), Is.EqualTo(new[] { "Sources", "Filters", "Spatial", "Reflections", "Decode", "Buses", "Master", "Control" }));
            var engine = new FakeLiveEngine();
            using var host = new StudioHost(5, engine);
            for (int i = 0; i < 90; i++) { engine.Report(host.Now, 10f); host.Step(); }
            VisualElement stages = host.Root.Q("stage-graph");
            Assert.That(stages.IsShown(), Is.True);
            Assert.That(host.Tab<ProfilerTab>().Live.Count, Is.EqualTo(90), "each report once");
            host.Step(30);
            Assert.That(host.Tab<ProfilerTab>().Live.Count, Is.EqualTo(90), "no report, no sample");
            for (int i = 1; i <= 8; i++) Assert.That(Shows(stages, Units.Micros(i * 10f)), Is.True, "stage " + i);
            Assert.That(Shows(stages, Units.Micros(360f)), Is.True, "the sum");
            Assert.That(stages.Query(className: "klang-stages__key").ToList().Count, Is.EqualTo(8), "a legend with a name for each colour");
            foreach (string text in new[] { "-18.0", "-20.0", "-21.0", "-1.5" }) Assert.That(Shows(host.Root.Current, text), Is.True, "loudness " + text);
            host.Press("stages");
            Assert.That(host.Root.Q("stage-graph").IsShown(), Is.False, "the minute of whole blocks");
            host.Press("stages");
            host.Press("fit");
            host.Step(6);
        }

        [Test] public void WithoutLiveData_TheOldGraphStays()
        {
            using var host = new StudioHost(5, new FakeEngine());
            host.Step(12);
            Assert.That(host.Root.Q("stage-graph").IsShown(), Is.False);
            Assert.That(host.Root.Q<StudioButton>("stages").enabledSelf, Is.False);
        }

        [Test] public void TheTableShowsHdrScoreAndPath_AndTheChosenVoiceStaysChosen()
        {
            var engine = new FakeLiveEngine();
            KlangHandle a = KlangHandle.Create(1, 1, 7), b = KlangHandle.Create(2, 1, 7);
            KlangId hit = KlangId.From("Hit"), wind = KlangId.From("Wind");
            NativeVoiceRecord first = FakeLiveEngine.Record(101, a, hit, new Vector3(3f, 0f, 0f), hdrDb: -4.5f, score: 812f), second = FakeLiveEngine.Record(102, b, wind, new Vector3(0f, 0f, 4f), hdrDb: 0f, score: 77f, spatial: KlangAbi.KLANG_SPATIAL_SOUNDFIELD);
            void Give(params NativeVoiceRecord[] records) { engine.Data.SetVoices(records); engine.Voices.Clear(); foreach (NativeVoiceRecord r in records) engine.Voices.Add(LiveData.ToInfo(r)); }

            using var host = new StudioHost(5, engine);
            engine.Report(host.Now, 1f);
            Give(first, second);
            host.Step(12);
            VoiceTable table = host.Tab<ProfilerTab>().Table;
            foreach (string text in new[] { "-4.5 dB", "812", "HRTF", "soundfield" }) Assert.That(Shows(table, text), Is.True, text);
            table.SetSelection(1);
            Assert.That(engine.Chosen, Is.EqualTo(102UL), "the engine is asked for the paths of this voice");
            Give(second, first);
            host.Step(12);
            Assert.That(table.selectedIndex, Is.Zero, "the voice moved up");
            Assert.That((table.Selected, engine.Chosen), Is.EqualTo((b, 102UL)));
            Give(first);
            host.Step(12);
            Assert.That((table.Selected.IsAssigned, engine.Chosen), Is.EqualTo((false, 0UL)), "the voice has ended");
        }

        [Test] public void TheLogNamesTheEventAndTheReason()
        {
            var engine = new FakeLiveEngine();
            using var host = new StudioHost(5, engine);
            engine.Report(host.Now, 1f);
            host.Step(12);
            VoiceLog log = host.Tab<ProfilerTab>().Log;
            Assert.That(log.Count, Is.Zero);
            engine.Data.AddEvent(new NativeEvent { kind = KlangAbi.KLANG_EVENT_VOICE_ENDED, detail = KlangAbi.KLANG_END_STOLEN }, KlangId.From("Hit"), host.Now);
            engine.Report(host.Now, 1f, s => { s.instances_cooldown = 3; return s; });
            host.Step(12);
            Assert.That(log.Count, Is.EqualTo(2));
            Assert.That(log.LineText(0), Is.EqualTo("Start refused: Not started: still in its cooldown"), "newest first");
            Assert.That(log.LineText(1), Does.Contain("Stolen"));
            Assert.That(Shows(log, "x 3"), Is.True);
            host.Press("clear-log");
            host.Step(12);
            Assert.That(log.Count, Is.Zero);
        }

        [Test] public void PortalsAndPathsAreListed()
        {
            var engine = new FakeLiveEngine();
            using var host = new StudioHost(5, engine);
            engine.Data.SetPortals(new[] { KlangV02StudioDataTests.Portal(7, new Vector3(2f, 1f, 0f), 0.25f) });
            var path = new KlangLinkPath { Voice = 1 };
            path.Path.portal_count = 1; path.Path.length_m = 6.5f;
            engine.Data.SetPaths(new[] { path });
            engine.Report(host.Now, 1f);
            host.Step(12);
            VisualElement list = host.Root.Q("portals");
            Assert.That(list.childCount, Is.EqualTo(2));
            Assert.That(Shows(list, "Portal 7"), Is.True);
            engine.Data.Portals.Clear(); engine.Data.Paths.Clear();
            host.Step(12);
            Assert.That(list.childCount, Is.Zero);
        }
    }
}
