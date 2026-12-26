#nullable enable
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;

namespace Klang.Tests
{
    /// <summary>
    /// What Klang Studio sees of a game and changes in it. Whatever is heard is rendered by the native engine; the game
    /// runs at the speed of the clock, so the times are the ones a listener has.
    /// </summary>
    public sealed class KlangV02LiveOverrideTests
    {
        private const float Tone = 0.17678f; // a sine of 0.25
        private KlangV02LiveRig? _rig;

        [TearDown] public void TearDown() { _rig?.Dispose(); _rig = null; }

        private KlangV02LiveRig Playing(KlangBackendMode backend = KlangBackendMode.Native, Action<KlangLinkOptions>? change = null)
        {
            _rig = new KlangV02LiveRig(backend, change);
            _rig.Play();
            _rig.Connect();
            _rig.Subscribe();
            for (int i = 0; i < 10; i++) _rig.Frame();
            if (backend == KlangBackendMode.Native) Assert.That(_rig.Rms, Is.EqualTo(Tone).Within(0.02f), "the tone before anything changes");
            return _rig;
        }

        private static uint Fader(KlangBusKind bus) => KlangAbi.Param(KlangAbi.KLANG_TARGET_BUS, (uint)bus, 0, KlangAbi.KLANG_BUS_P_GAIN);

        /// <summary>Time from the message to the sound, in frames of 1/60 s of rendered audio.</summary>
        private static float MillisecondsUntil(KlangV02LiveRig rig, Func<bool> heard)
        {
            for (int frame = 1; frame <= 60; frame++)
            {
                rig.Client!.Pump();
                System.Threading.Thread.Sleep(5); // the way through the socket, which takes the server up to 3 ms
                rig.GameFrame();
                if (heard()) return frame * 1000f / 60f;
            }

            Assert.Fail("not heard within a second");
            return 0f;
        }

        // ---- Telemetry ----

        [Test] public void EveryTopicArrives([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode backend)
        {
            KlangV02LiveRig rig = Playing(backend);
            rig.Run(0.2);
            foreach (KlangLinkMessage type in new[] { KlangLinkMessage.Stats, KlangLinkMessage.Meters, KlangLinkMessage.Voices, KlangLinkMessage.Names })
                Assert.That(rig.Frames.ContainsKey(type), type + " did not arrive");
            Assert.That(rig.Frames[KlangLinkMessage.Names], Is.EqualTo(1), "names come once");
            ReadOnlySpan<NativeVoiceRecord> voices = MemoryMarshal.Cast<byte, NativeVoiceRecord>(rig.Last[KlangLinkMessage.Voices]);
            Assert.That(voices.Length, Is.EqualTo(1));
            Assert.That(voices[0].source, Is.EqualTo(rig.Bank.events[0].Id.Value), "the voice says which event it is");
            Assert.That(voices[0].bus, Is.EqualTo((uint)KlangBusKind.Sfx));
            var snapshot = MemoryMarshal.Read<NativeTelemetrySnapshot>(rig.Last[KlangLinkMessage.Stats]);
            if (backend == KlangBackendMode.Silent) return;
            Assert.That(snapshot.real_voices, Is.EqualTo(1u));
            var stats = MemoryMarshal.Read<NativeEngineStats>(rig.Last[KlangLinkMessage.Stats].AsSpan(144));
            Assert.That(StageSum(stats), Is.GreaterThan(0f), "no stage has a time");
            ReadOnlySpan<NativeMeterFrame> meters = MemoryMarshal.Cast<byte, NativeMeterFrame>(rig.Last[KlangLinkMessage.Meters]);
            Assert.That(meters.Length, Is.GreaterThan(1));
        }

        private static unsafe float StageSum(NativeEngineStats stats)
        {
            float sum = 0f;
            for (int i = 0; i < 8; i++) sum += stats.stage_us[i];
            return sum;
        }

        [Test] public void EventsSayWhichSoundTheyAreAbout()
        {
            KlangV02LiveRig rig = Playing();
            KlangHandle handle = rig.Play();
            rig.Until(() => rig.Events.Exists(e => e.kind == KlangAbi.KLANG_EVENT_VOICE_STARTED && e.track == rig.Bank.events[0].Id.Value), "the start");
            rig.Engine.Stop(handle, 0.01f);
            rig.Until(() => rig.Events.Exists(e => e.kind == KlangAbi.KLANG_EVENT_VOICE_ENDED && e.track == rig.Bank.events[0].Id.Value && e.detail == KlangAbi.KLANG_END_STOPPED), "the end");
        }

        [Test] public void NamesCarryTheKeysOfTheBank()
        {
            KlangV02LiveRig rig = Playing(KlangBackendMode.Silent);
            var seen = new List<string>();
            ReadOnlySpan<byte> payload = rig.Last[KlangLinkMessage.Names];
            while (!payload.IsEmpty)
            {
                var name = MemoryMarshal.Read<KlangLinkName>(payload);
                seen.Add(name.Kind + " " + name.Index + " " + (name.Kind == KlangLinkNameKind.Engine ? name.Id.ToString() : System.Text.Encoding.UTF8.GetString(payload.Slice(16, name.Bytes).ToArray())));
                payload = payload.Slice(16 + name.Bytes);
            }

            Assert.That(seen, Is.EqualTo(new[] { "Engine 0 " + KlangV02LiveRig.Rate, "Event 0 Live/Tone", "Snapshot 0 Live/Quiet" }));
        }

        [Test] public void TelemetryStopsWhenNobodyListens()
        {
            KlangV02LiveRig rig = Playing();
            KlangLinkSubscribe none = KlangLinkSubscribe.Default;
            none.Topics = KlangLinkTopics.None;
            Assert.That(rig.Ask(rig.Client!.Send(KlangLinkMessage.Subscribe, none)), Is.Zero);
            int stats = rig.Frames[KlangLinkMessage.Stats];
            rig.Run(0.2);
            Assert.That(rig.Frames[KlangLinkMessage.Stats], Is.EqualTo(stats));
        }

        // ---- Overrides ----

        [Test] public void AFaderIsHeardWithinAHundredMilliseconds()
        {
            KlangV02LiveRig rig = Playing();
            rig.Client!.Set(Fader(KlangBusKind.Sfx), 0.1f);
            float took = MillisecondsUntil(rig, () => rig.Rms < Tone * 0.11f);
            TestContext.WriteLine("fader heard after " + took.ToString("0.0") + " ms");
            Assert.That(took, Is.LessThanOrEqualTo(100f));
        }

        [Test] public unsafe void AnEqBandIsHeardWithinAHundredMilliseconds()
        {
            KlangV02LiveRig rig = Playing();
            // One value of the band that the mixer has: 1 kHz, where the tone is, down by 18 dB.
            rig.Client!.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_DSP, (uint)KlangBusKind.Sfx, 0, KlangAbi.KLANG_EQ_P_GAIN_DB), -18f);
            float took = MillisecondsUntil(rig, () => rig.Rms < Tone * 0.15f);
            TestContext.WriteLine("EQ band heard after " + took.ToString("0.0") + " ms");
            Assert.That(took, Is.LessThanOrEqualTo(100f));
        }

        [Test] public unsafe void AWholeEffectCanBeReplacedAndComesBack()
        {
            KlangV02LiveRig rig = Playing();
            NativeDspParams eq;
            rig.Engine.Api.DspDefault(KlangAbi.KLANG_DSP_EQ4, &eq);
            eq.mode = KlangAbi.KLANG_EQ_BAND_LOWPASS;
            eq.p[KlangAbi.KLANG_EQ_P_FREQ_HZ] = 60f;
            eq.p[KlangAbi.KLANG_EQ_P_Q] = 0.707f;
            Assert.That(rig.Ask(rig.Client!.SetDsp((uint)KlangBusKind.Sfx, 0, eq)), Is.Zero);
            rig.Until(() => rig.Rms < Tone * 0.05f, "the low-pass");
            Assert.That(rig.Ask(rig.Client.Send(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty)), Is.Zero);
            rig.Until(() => Math.Abs(rig.Rms - Tone) < 0.02f, "the way back");
            Assert.That(rig.Session.Overrides.IsEmpty);
        }

        [Test] public void MuteSnapshotAndParameterWorkAndGoBack()
        {
            KlangV02LiveRig rig = Playing();
            KlangLinkClient client = rig.Client!;
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.SetBusFlags, new KlangLinkSetBusFlags { Bus = (uint)KlangBusKind.Sfx, Flags = KlangAbi.KLANG_BUS_FLAG_MUTE, RampMs = 10f })), Is.Zero);
            rig.Until(() => rig.Rms < 0.0005f, "the mute");
            Revert();

            Assert.That(rig.Ask(client.Send(KlangLinkMessage.ApplySnapshot, new KlangLinkApplySnapshot { Index = 0, Transition = new NativeSnapshotTransition { weight = 1f, duration_ms = 20f } })), Is.Zero);
            rig.Until(() => rig.Rms < Tone * 0.02f, "the snapshot");
            Revert();

            Assert.That(rig.Ask(client.NameParameters(new[] { KlangRtpcId.From("Level") })), Is.Zero);
            client.Set(KlangAbi.KLANG_TARGET_RTPC << 24, 1f);
            rig.Until(() => rig.Rms < Tone * 0.02f, "the parameter");
            Revert();

            void Revert()
            {
                Assert.That(rig.Ask(client.Send(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty)), Is.Zero);
                rig.Until(() => Math.Abs(rig.Rms - Tone) < 0.02f, "the way back");
            }
        }

        [Test] public void AnOverrideStaysWhenTheGameMovesTheSameFader()
        {
            KlangV02LiveRig rig = Playing();
            rig.Client!.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => rig.Rms < Tone * 0.11f, "the override");
            Assert.That(rig.Engine.SetBusGain(KlangBusKind.Sfx, -6.0206f, 0f).IsOk);
            for (int i = 0; i < 12; i++) rig.Frame();
            Assert.That(rig.Rms, Is.EqualTo(Tone * 0.1f).Within(0.003f), "the game took the fader back");
            // The way back leads to what the game wants now, not to what it wanted before.
            Assert.That(rig.Ask(rig.Client.Send(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty)), Is.Zero);
            rig.Until(() => Math.Abs(rig.Rms - Tone * 0.5f) < 0.005f, "the game's own value");
        }

        [Test] public void ChangesStayForAWhileAfterTheClientHasGoneAndThenRevert()
        {
            KlangV02LiveRig rig = Playing(change: options => options.KeepSeconds = 0.5);
            rig.Client!.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => rig.Rms < Tone * 0.11f, "the override");
            rig.Client.Dispose();
            rig.Until(() => !rig.Session.IsConnected, "the end");
            double gone = KlangLinkClock.Seconds;
            rig.Run(0.3);
            Assert.That(rig.Rms, Is.LessThan(Tone * 0.11f), "it went back too early");
            rig.Until(() => Math.Abs(rig.Rms - Tone) < 0.02f, "the way back");
            Assert.That(KlangLinkClock.Seconds - gone, Is.EqualTo(0.55).Within(0.2));
            Assert.That(new KlangLinkOptions().KeepSeconds, Is.EqualTo(5.0), "what a player uses");
        }

        [Test] public void AClientThatComesBackInTimeFindsItsChanges()
        {
            KlangV02LiveRig rig = Playing(change: options => options.KeepSeconds = 0.5);
            rig.Client!.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => rig.Rms < Tone * 0.11f, "the override");
            rig.Client.Dispose();
            rig.Until(() => !rig.Session.IsConnected, "the end");
            rig.Connect();
            rig.Run(0.8);
            Assert.That(rig.Rms, Is.LessThan(Tone * 0.11f));
        }

        [Test] public void AnotherEngineGetsTheSameChanges()
        {
            KlangV02LiveRig rig = Playing();
            rig.Client!.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => rig.Rms < Tone * 0.11f, "the override");
            KlangEngineConfig config = rig.Engine.Config;
            using KlangEngine second = KlangEngine.Create(config, rig.Bank).Value!;
            Assert.That(second.Play(new KlangPlayRequest(rig.Bank.events[0].Id)).IsOk);
            var block = new float[KlangV02LiveRig.Block * 2];
            rig.Session.Attach(second, rig.Bank);
            for (int i = 0; i < 15; i++) { second.Update(); second.RenderOffline(block, 2); rig.Session.EndFrame(); rig.Client.Pump(); }
            double sum = 0.0;
            foreach (float sample in block) sum += sample * sample;
            Assert.That(Math.Sqrt(sum / block.Length), Is.EqualTo(Tone * 0.1f).Within(0.004f));
            Assert.That(rig.Engine.LiveTap, Is.Null, "the first engine is still tapped");
            rig.Session.Attach(null, null);
        }

        [Test] public void NonsenseIsRefusedAndChangesNothing()
        {
            KlangV02LiveRig rig = Playing();
            KlangLinkClient client = rig.Client!;
            const int invalid = KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.SetBusFlags, new KlangLinkSetBusFlags { Bus = 29 })), Is.EqualTo(invalid));
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.ApplySnapshot, new KlangLinkApplySnapshot { Index = 9 })), Is.EqualTo(invalid));
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.ApplySnapshot, new KlangLinkApplySnapshot { Transition = new NativeSnapshotTransition { weight = float.NaN } })), Is.EqualTo(invalid));
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.SetPortalOpenness, new KlangLinkPortalOpenness { Portal = 0, Openness = 1f })), Is.EqualTo(invalid));
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.SetDsp, new KlangLinkSetDsp { Bus = 2, Slot = 200 })), Is.EqualTo(invalid));
            KlangLinkSubscribe wrong = KlangLinkSubscribe.Default;
            wrong.SelectedCount = 9;
            Assert.That(rig.Ask(client.Send(KlangLinkMessage.Subscribe, wrong)), Is.EqualTo(invalid));
            foreach (float value in new[] { float.NaN, float.PositiveInfinity })
            {
                client.Set(Fader(KlangBusKind.Sfx), value);
                client.Pump();
                Assert.That(rig.Ask(client.Send(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty)), Is.Zero);
            }

            client.Set(KlangAbi.KLANG_TARGET_RTPC << 24 | 7u, 1f); // a number without a name
            client.Set(0xFF000000u, 1f);
            rig.Run(0.1);
            Assert.That(rig.Session.Overrides.IsEmpty);
            Assert.That(rig.Rms, Is.EqualTo(Tone).Within(0.02f));
        }

        [Test] public void AClientIsAnsweredWhileNoEngineRuns()
        {
            KlangV02LiveRig rig = Playing(KlangBackendMode.Silent);
            rig.Session.Attach(null, null);
            uint asked = rig.Client!.Send(KlangLinkMessage.SetBusFlags, new KlangLinkSetBusFlags { Bus = 2 });
            for (int i = 0; i < 100 && !rig.Results.ContainsKey(asked); i++) { rig.Client.Pump(); rig.Session.EndFrame(); System.Threading.Thread.Sleep(2); }
            Assert.That(rig.Results[asked], Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_ENGINE));
        }

        [Test] public void AParameterTheGameDoesNotHaveIsRefused_AndTheFaderNextToItMoves()
        {
            KlangV02LiveRig rig = Playing();
            rig.Client!.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_RTPC, 0, 0, 40), 0.5f); // nobody has named number 40
            rig.Client.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => Mathf.Abs(rig.Rms - 0.1f * Tone) < 0.003f, "the fader");
            Assert.That(rig.Results.Values, Has.Member(KlangAbi.KLANG_STATUS_INVALID_ARGUMENT), "the client is told about the other one");
        }

        [Test] public void ANumberThatIsNoneRefusesTheWholeMessage([Values(float.NaN, float.PositiveInfinity)] float value)
        {
            KlangV02LiveRig rig = Playing();
            rig.Client!.Set(Fader(KlangBusKind.Music), value);
            rig.Client.Set(Fader(KlangBusKind.Sfx), 0.1f);
            rig.Until(() => rig.Results.ContainsValue(KlangAbi.KLANG_STATUS_INVALID_ARGUMENT), "the refusal");
            rig.Run(0.2);
            Assert.That(rig.Rms, Is.EqualTo(Tone).Within(0.02f));
            Assert.That(rig.Session.Overrides.IsEmpty);
        }

        [Test] public void OnlyTheNewestValueOfAFaderIsSent()
        {
            KlangV02LiveRig rig = Playing(KlangBackendMode.Silent);
            int before = rig.Results.Count;
            double start = KlangLinkClock.Seconds;
            for (int i = 0; i < 3000; i++) { rig.Client!.Set(Fader(KlangBusKind.Sfx), i / 3000f); rig.Client.Pump(); }
            double took = KlangLinkClock.Seconds - start;
            rig.Run(0.2);
            Assert.That(rig.Results.Count - before, Is.LessThanOrEqualTo((int)(took * 60.0) + 2));
            Assert.That(rig.Results.Count - before, Is.GreaterThan(0));
        }
    }
}
