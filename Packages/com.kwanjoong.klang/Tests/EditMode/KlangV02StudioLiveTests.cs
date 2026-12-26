#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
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
    /// <summary>The whole window, connected through a real socket to a game in the same process.</summary>
    internal sealed class KlangV02StudioRig : IDisposable
    {
        internal readonly KlangV02LiveRig Game;
        internal readonly StudioHost Host;
        private readonly string _secretBefore, _folder;

        internal KlangV02StudioRig(int tab = 3, KlangBackendMode backend = KlangBackendMode.Native, string secret = "", Action<KlangLinkOptions>? change = null, bool connect = true, bool dark = true, int gameFrames = 10)
        {
            Game = new KlangV02LiveRig(backend, change);
            _secretBefore = StudioSecret.FilePath;
            _folder = Path.Combine(Path.GetTempPath(), "KlangStudioLive" + Guid.NewGuid().ToString("N"));
            StudioSecret.FilePath = Path.Combine(_folder, "secret.txt");
            StudioSecret.Write(secret);
            StudioStateStore.Persist = false;
            Host = new StudioHost(tab, dark: dark);
            Host.State.mixer = Game.Mixer;
            Host.State.openEvent = Game.Bank.events[0];
            Host.Root.RefreshAll();
            Host.Root.SelectTab(tab == 1 ? 1 : 0);
            Host.Root.SelectTab(tab - 1); // builds the page with its assets open
            Game.Play();
            for (int i = 0; i < gameFrames; i++) Game.GameFrame();
            if (connect) Connect();
        }

        internal StudioLink Link => Host.Session.Link;
        internal StudioOverrides Overrides => Link.Overrides;

        internal void Connect()
        {
            Link.Connect("127.0.0.1", Game.Server.Port);
            Until(() => Host.Session.IsRemote || Link.Problem.Length > 0, "the connection");
            Assert.That(Host.Session.IsRemote, Is.True, Link.Problem);
        }

        /// <summary>A frame of the game and one of the window.</summary>
        internal void Frame()
        {
            Host.Step();
            Thread.Sleep(3);
            Game.GameFrame();
        }

        internal void Frames(int count) { for (int i = 0; i < count; i++) Frame(); }

        internal void Until(Func<bool> done, string what, double seconds = 5.0)
        {
            double end = KlangLinkClock.Seconds + seconds;
            while (!done()) { Assert.That(KlangLinkClock.Seconds, Is.LessThan(end), "waited " + seconds + " s for " + what + "; " + Link.Problem + Overrides.Problem); Frame(); }
        }

        internal MixerStrip Strip(KlangBusKind bus) => Host.Tab<MixerTab>().Strips.Single(s => s.Id == bus);
        internal string[] Changes => Overrides.Entries.Select(e => e.Label + ": " + e.Old + " > " + e.New).ToArray();

        public void Dispose()
        {
            Host.Dispose();
            Game.Dispose();
            StudioSecret.FilePath = _secretBefore;
            StudioStateStore.Persist = true;
            if (Directory.Exists(_folder)) Directory.Delete(_folder, true);
        }
    }

    /// <summary>Klang Studio with a connected game: gate U11 as its user sees it.</summary>
    public sealed class KlangV02StudioLiveTests
    {
        private const float Tone = 0.17678f; // a sine of 0.25
        private const string Band = "buses.Array.data[2].rack.Array.data[0].bands.Array.data[0].gainDb";
        private KlangV02StudioRig? _rig;

        [TearDown] public void TearDown() { _rig?.Dispose(); _rig = null; }
        private KlangV02StudioRig Rig(int tab = 3, KlangBackendMode backend = KlangBackendMode.Native, string secret = "", Action<KlangLinkOptions>? change = null, bool connect = true, int gameFrames = 10) => _rig = new KlangV02StudioRig(tab, backend, secret, change, connect, gameFrames: gameFrames);

        private static bool Shows(VisualElement root, string text) => root.Query<Label>().ToList().Exists(l => l.text == text);
        private static bool Near(float value, float expected) => Mathf.Abs(value - expected) < 0.02f * Tone + 0.02f * expected;

        // ---- who is connected ----

        [Test] public void AConnectedGameTakesOverTheWindow_AndGivesItBack()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent, connect: false);
            Assert.That(rig.Host.Root.LiveBar.IsShown(), Is.False, "nothing in the way of somebody who does not use it");
            rig.Connect();
            rig.Frames(15);
            StudioSession session = rig.Host.Session;
            Assert.That((session.Backend, session.BackendLabel), Is.EqualTo((StudioBackend.ConnectedGame, "This machine")));
            Assert.That(ReferenceEquals(session.Telemetry, session.Engine) && ReferenceEquals(session.Mixer, session.Engine), Is.True);
            Assert.That(rig.Host.Root.Q<StudioButton>("device").Text, Does.StartWith("This machine"));
            Assert.That(rig.Host.Root.LiveBar.IsShown() && Shows(rig.Host.Root.LiveBar, "Loopback on This machine"), Is.True);
            rig.Host.Press("live-connect");
            rig.Frame();
            Assert.That((session.Backend, rig.Host.Root.LiveBar.IsShown()), Is.EqualTo((StudioBackend.BuiltInPreview, false)));
        }

        [Test] public void AGameThatStartsItsEngineLater_StillTellsTheRate()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent, connect: false, gameFrames: 0);
            rig.Link.Connect("127.0.0.1", rig.Game.Server.Port);
            for (int i = 0; i < 600 && !rig.Host.Session.IsRemote; i++) { rig.Host.Step(); rig.Game.Session.EndFrame(); Thread.Sleep(5); }
            Assert.That(rig.Host.Session.IsRemote, Is.True, rig.Link.Problem);
            KlangEngineStats stats = default;
            rig.Until(() => rig.Host.Session.Telemetry!.TryReadStats(out stats) && stats.SampleRate == KlangV02LiveRig.Rate, "the rate");
            rig.Frames(15);
            Assert.That(rig.Host.Root.Q<StudioButton>("device").Text, Does.Contain("48k/"));
        }

        [Test] public void EveryTabWorksWhileAGameIsConnected()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent);
            for (int tab = 0; tab < StudioRoot.TabCount; tab++)
            {
                rig.Host.Root.SelectTab(tab);
                rig.Frames(12);
                rig.Host.Root.RefreshAll();
                rig.Host.Root.ToggleAudition();
                rig.Frames(3);
                rig.Host.Session.StopAll();
            }

            Assert.That(rig.Host.Session.IsRemote, Is.True);
        }

        [Test] public void AWrongSecretIsExplained_AndTheRightOneConnects()
        {
            KlangV02StudioRig rig = Rig(secret: "not the secret, but long", backend: KlangBackendMode.Silent, change: o => o.Secret = KlangV02LiveRig.Secret, connect: false);
            rig.Link.Connect("127.0.0.1", rig.Game.Server.Port);
            rig.Until(() => rig.Link.Problem.Length > 0, "the refusal");
            Assert.That(rig.Link.Problem.ToLowerInvariant(), Does.Contain("secret").And.Not.Contain("not the secret"));
            StudioSecret.Write(KlangV02LiveRig.Secret);
            rig.Connect();
        }

        [Test] public void ALostGameIsSaid_AndItsChangesStay()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent);
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            rig.Frames(3);
            rig.Game.Server.Dispose();
            rig.Until(() => !rig.Host.Session.IsRemote, "the end");
            rig.Host.Step(20);
            Assert.That(rig.Link.Problem, Is.Not.Empty);
            Assert.That(Shows(rig.Host.Root.LiveBar, "Not connected") && Shows(rig.Host.Root.LiveBar, rig.Link.Problem), Is.True);
            Assert.That(rig.Changes, Is.EqualTo(new[] { "Sfx, gain: 0.0 dB > -20.0 dB" }));
            Assert.That(rig.Host.Root.Q<StudioButton>("live-write").enabledSelf, Is.True, "they can still be written");
        }

        [Test] public void TheDeviceListConnects_AndCloses()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent, connect: false);
            rig.Host.Press("device");
            StudioDevicePanel panel = rig.Host.Root.Devices;
            Assert.That(panel.IsOpen, Is.True);
            foreach (string name in new[] { "device-editor", "device-local" }) Assert.That(panel.Q<Button>(name), Is.Not.Null, name);
            Assert.That(panel.Q<TextField>("live-secret").isPasswordField, Is.True);
            rig.Host.Key(KeyCode.Escape);
            Assert.That(panel.IsOpen, Is.False);
            rig.Host.Press("device");
            panel.Q<TextField>("live-address").value = "127.0.0.1:" + rig.Game.Server.Port;
            panel.Q<StudioButton>("live-address-connect").Press();
            rig.Until(() => rig.Host.Session.IsRemote, "the connection");
            Assert.That(panel.IsOpen, Is.False, "the list has done its work");
        }

        // ---- mixing ----

        [Test] public void AFaderInStudioIsHeardInTheGame_AndTheAssetStays()
        {
            KlangV02StudioRig rig = Rig();
            KlangMixerSO asset = rig.Game.Mixer;
            string before = EditorJsonUtility.ToJson(asset);
            Assert.That(rig.Game.Rms, Is.EqualTo(Tone).Within(0.01f));
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            int frames = 0;
            while (rig.Game.Rms > Tone * 0.11f && frames < 60) { rig.Frame(); frames++; }
            TestContext.WriteLine("fader in Studio heard after " + (frames * 1000f / 60f).ToString("0.0") + " ms");
            Assert.That(frames, Is.LessThanOrEqualTo(6), "100 ms are 6 frames");
            Assert.That(rig.Changes, Is.EqualTo(new[] { "Sfx, gain: 0.0 dB > -20.0 dB" }));
            Assert.That(rig.Strip(KlangBusKind.Sfx).ClassListContains("klang-override"), Is.True, "what was changed is marked");
            Assert.That(rig.Strip(KlangBusKind.Music).ClassListContains("klang-override"), Is.False);
            Assert.That(EditorJsonUtility.ToJson(asset), Is.EqualTo(before));
        }

        [Test] public void AnEqBandInStudioIsHeardInTheGame()
        {
            KlangV02StudioRig rig = Rig();
            StudioAssets.Set(rig.Host.Session.MixerAsset!, Band, -18f);
            int frames = 0;
            while (rig.Game.Rms > Tone * 0.15f && frames < 60) { rig.Frame(); frames++; }
            TestContext.WriteLine("EQ band in Studio heard after " + (frames * 1000f / 60f).ToString("0.0") + " ms");
            Assert.That(frames, Is.LessThanOrEqualTo(6), "100 ms are 6 frames");
            Assert.That(rig.Changes, Is.EqualTo(new[] { "Sfx, Equalizer band 1, gain: 0.0 dB > -18.0 dB" }));
        }

        [Test] public void WriteToAssetsIsOneStepForUndo()
        {
            KlangV02StudioRig rig = Rig();
            KlangMixerSO asset = rig.Game.Mixer;
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -12f;
            StudioAssets.Set(rig.Host.Session.MixerAsset!, Band, 3f);
            rig.Frames(3);
            Undo.IncrementCurrentGroup();
            rig.Host.Press("live-write");
            KlangEqDsp.Band Eq() => ((KlangEqDsp)asset.buses[2].rack[0]).bands[0];
            Assert.That((asset.buses[2].gainDb, Eq().gainDb), Is.EqualTo((-12f, 3f)));
            Assert.That(rig.Changes, Is.Empty, "game and asset are the same now");
            rig.Frames(5);
            float written = rig.Game.Rms;
            Undo.FlushUndoRecordObjects();
            Undo.PerformUndo();
            Assert.That((asset.buses[2].gainDb, Eq().gainDb), Is.EqualTo((0f, 0f)), "both come back with one Undo");
            rig.Frames(5);
            Assert.That(rig.Overrides.WritableCount, Is.EqualTo(2), "they are changes of the game again");
            Assert.That(Near(rig.Game.Rms, written), Is.True, "the game does not jump");
        }

        [Test] public void UndoOfAnEditReachesTheGame()
        {
            KlangV02StudioRig rig = Rig();
            Undo.IncrementCurrentGroup();
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            rig.Until(() => Near(rig.Game.Rms, Tone * 0.1f), "the fader");
            Undo.FlushUndoRecordObjects();
            Undo.PerformUndo();
            rig.Until(() => Near(rig.Game.Rms, Tone), "the way back");
            Assert.That((rig.Changes.Length, rig.Strip(KlangBusKind.Sfx).Fader.Db), Is.EqualTo((0, 0f)));
        }

        [Test] public void OneChangeCanBeWritten_AndAnotherTakenBack()
        {
            KlangV02StudioRig rig = Rig();
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            rig.Strip(KlangBusKind.Music).Fader.Db = -6f;
            rig.Frames(6);
            rig.Host.Press("live-changes");
            List<VisualElement> rows = rig.Host.Root.LiveBar.Query("override").ToList();
            Assert.That(rows.Count, Is.EqualTo(2));
            rows.Single(r => Shows(r, "Music, gain")).Q<StudioButton>("write-one").Press();
            Assert.That((rig.Game.Mixer.buses[1].gainDb, rig.Game.Mixer.buses[2].gainDb), Is.EqualTo((-6f, 0f)), "only the one that was clicked");
            rig.Host.Root.LiveBar.Query("override").ToList().Single().Q<StudioButton>("revert-one").Press();
            rig.Until(() => Near(rig.Game.Rms, Tone), "the old level");
            Assert.That(rig.Changes, Is.Empty);
            Assert.That(rig.Strip(KlangBusKind.Sfx).Fader.Db, Is.Zero, "the fader shows it, too");
        }

        [Test] public void RevertAllGoesBackEverywhere()
        {
            KlangV02StudioRig rig = Rig();
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            StudioAssets.Set(rig.Host.Session.MixerAsset!, Band, -18f);
            rig.Host.Session.SetSnapshot(rig.Game.Bank.snapshots[0], 1f, 0f);
            rig.Until(() => rig.Game.Rms < Tone * 0.002f, "three cuts at once");
            Assert.That(rig.Changes.Length, Is.EqualTo(3));
            rig.Host.Press("live-revert");
            rig.Until(() => Near(rig.Game.Rms, Tone), "the old level");
            Assert.That(rig.Changes, Is.Empty);
            Assert.That(rig.Game.Session.Overrides.IsEmpty, Is.True);
        }

        [Test] public void MutesAreForListening_AndNoChange()
        {
            KlangV02StudioRig rig = Rig();
            rig.Host.Session.SetMute(KlangBusKind.Sfx, true);
            rig.Until(() => rig.Game.Rms < 1e-4f, "the mute");
            Assert.That(rig.Changes, Is.Empty);
            rig.Host.Session.SetMute(KlangBusKind.Sfx, false);
            rig.Until(() => Near(rig.Game.Rms, Tone), "the way back");
        }

        [Test] public void NothingIsWrittenWithoutTheClick()
        {
            KlangV02StudioRig rig = Rig();
            KlangBankSO bank = rig.Game.Bank;
            var assets = new List<KlangAssetSO> { bank, bank.mixer!, bank.events[0], bank.snapshots[0] };
            string[] before = assets.Select(a => EditorJsonUtility.ToJson(a)).ToArray();
            int[] dirty = assets.Select(a => EditorUtility.GetDirtyCount(a)).ToArray();

            foreach (MixerStrip strip in rig.Host.Tab<MixerTab>().Strips) strip.Fader.Db = -7f;
            StudioAssets.Set(rig.Host.Session.MixerAsset!, Band, 5f);
            foreach (string field in new[] { "hdr-on", "add-group", "add-effect", "add-modulator" })
                if (rig.Host.Root.Current.Q<StudioButton>(field) is { enabledInHierarchy: true } button && field != "add-effect") button.Press();
            rig.Frames(5);
            rig.Host.Session.SetSnapshot(bank.snapshots[0], 0.5f, 0f);
            rig.Host.Root.SelectTab(0);
            rig.Host.Tab<EventsTab>().Parameters.Bar("Level")!.Value = 0.5f;
            rig.Host.Tab<EventsTab>().AddLayer(1, typeof(KlangSampleNode));
            rig.Frames(5);
            Assert.That(rig.Overrides.WritableCount, Is.GreaterThanOrEqualTo(6));
            rig.Host.Press("live-connect");
            rig.Host.Step(5);
            rig.Connect();
            rig.Frames(5);
            rig.Host.Root.RefreshAll();
            rig.Host.Session.StopAll();
            rig.Host.Press("live-revert");
            rig.Frames(5);
            rig.Host.Dispose();
            Assert.That(assets.Select(a => EditorJsonUtility.ToJson(a)), Is.EqualTo(before));
            Assert.That(assets.Select(a => EditorUtility.GetDirtyCount(a)), Is.EqualTo(dirty), "not even marked as changed");
        }

        [Test] public void ADisconnectedGameGoesBack_AndGetsTheChangesAgain()
        {
            KlangV02StudioRig rig = Rig();
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            rig.Until(() => Near(rig.Game.Rms, Tone * 0.1f), "the fader");
            rig.Link.Disconnect();
            rig.Until(() => Near(rig.Game.Rms, Tone), "the game's own level, some time after the end");
            Assert.That(rig.Changes.Length, Is.EqualTo(1), "Studio keeps them");
            rig.Connect();
            rig.Until(() => Near(rig.Game.Rms, Tone * 0.1f), "the same change, sent again");
        }

        [Test] public void AScriptReloadKeepsTheChanges()
        {
            KlangV02StudioRig rig = Rig();
            rig.Strip(KlangBusKind.Sfx).Fader.Db = -20f;
            rig.Frames(3);
            rig.Link.RememberForReload();
            rig.Host.Session.Dispose();
            using var after = new StudioSession(() => rig.Host.Now, silent: true, state: rig.Host.State);
            after.SetMixer(rig.Host.State.mixer);
            after.Link.Resume();
            for (int i = 0; i < 400 && !after.IsRemote; i++) { after.Pump(); rig.Game.GameFrame(); Thread.Sleep(5); }
            Assert.That(after.IsRemote, Is.True, after.Link.Problem);
            Assert.That(after.Link.Overrides.WritableCount, Is.EqualTo(1), "the copy outlives the reload");
            for (int i = 0; i < 60 && !Near(rig.Game.Rms, Tone * 0.1f); i++) { after.Pump(); rig.Game.GameFrame(); Thread.Sleep(5); }
            Assert.That(Near(rig.Game.Rms, Tone * 0.1f), Is.True);
        }

        [Test] public void WhatTheLinkCannotChangeIsLocked()
        {
            KlangV02StudioRig rig = Rig(backend: KlangBackendMode.Silent);
            foreach (string name in new[] { "add-effect", "add-group" }) Assert.That(rig.Host.Root.Current.Q<StudioButton>(name).enabledInHierarchy, Is.False, name);
            rig.Host.Press("live-connect");
            rig.Frame();
            foreach (string name in new[] { "add-effect", "add-group" }) Assert.That(rig.Host.Root.Current.Q<StudioButton>(name).enabledInHierarchy, Is.True, name);
        }

        // ---- events, foley and music ----

        [Test] public void TheEventsTabMovesParametersOfTheGame_AndNothingElse()
        {
            KlangV02StudioRig rig = Rig(tab: 1);
            var tab = rig.Host.Tab<EventsTab>();
            Assert.That(tab.Audition(), Is.False, "the game plays its own sounds");
            Assert.That(rig.Host.Session.IsAuditioning, Is.False);
            int nodes = tab.Asset!.nodes.Count;
            tab.AddLayer(1, typeof(KlangSampleNode));
            Assert.That(tab.Asset.nodes.Count, Is.EqualTo(nodes), "an edit would go into the asset and not into the game");
            rig.Frames(5);
            Assert.That(rig.Host.Root.Q<StudioButton>("play").enabledSelf, Is.False);
            tab.Parameters.Bar("Level")!.Value = 0.5f; // -20 dB on the curve of the event
            rig.Until(() => Near(rig.Game.Rms, Tone * 0.1f), "the parameter");
            Assert.That(rig.Changes, Is.EqualTo(new[] { "Parameter Level: of the game > 0.50" }));
            Assert.That(rig.Overrides.WritableCount, Is.Zero, "no asset has a place for it");
            Assert.That(rig.Host.Root.Q<StudioButton>("live-write").enabledSelf, Is.False);
        }

        [Test] public void MaterialsAreStillAuditionedHere()
        {
            KlangV02StudioRig rig = Rig(tab: 2, backend: KlangBackendMode.Silent);
            Assert.That(rig.Host.Root.Current.Audition(), Is.True);
            Assert.That(rig.Host.Session.IsAuditioning, Is.True, "on the preview of this Editor");
        }

        // ---- the profiler ----

        [Test] public void TheProfilerShowsTheGame()
        {
            KlangV02StudioRig rig = Rig(tab: 5);
            var tab = rig.Host.Tab<ProfilerTab>();
            rig.Until(() => tab.Live.Count > 30 && tab.Table.Count > 0, "the telemetry");
            rig.Frames(12);
            Assert.That(tab.Table.Voices[0].Event, Is.EqualTo(rig.Game.Bank.events[0].Id));
            Assert.That(Shows(tab.Table, "Live/Tone"), Is.True, "with the name that the game gives it");
            Assert.That(tab.Live.Total(tab.Live.Count - 1), Is.GreaterThan(0f));
            Assert.That(tab.Live.Momentary(tab.Live.Count - 1), Is.EqualTo(PreviewMath.ToDb(0.25f)).Within(2.5f), "a sine of -12 dBFS on both sides, in LUFS");

            // Below what can be heard, the engine takes the voice off the list of real ones, and Studio says why.
            rig.Game.Engine.SetBusGain(KlangBusKind.Sfx, -90f, 0f);
            rig.Until(() => tab.Log.Count > 0, "the reason why it went silent");
            Assert.That(tab.Log.LineText(0), Does.StartWith("Live/Tone: Silent for now: too quiet"));
            double age = rig.Host.Now - rig.Host.Session.Live!.Data.Log[0].Time;
            Assert.That(age, Is.InRange(0.0, 2.0), "seconds of the window, not of another clock");
            rig.Host.Root.SelectTab(2);
            rig.Frames(5);
            Assert.That(rig.Host.Session.Live!.Data.VoiceCount, Is.GreaterThan(0), "the last picture");
        }
    }
}
