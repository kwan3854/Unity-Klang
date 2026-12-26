#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Text.RegularExpressions;
using Klang.Authoring;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using Unity.Collections.LowLevel.Unsafe;
using UnityEditor;
using UnityEngine;

namespace Klang.Tests
{
    /// <summary>
    /// What the six parallel parts of v0.2 share. A feature that is not there yet has to say so, and everything else has to
    /// work as it did in v0.1. The tests follow the capability bits, so they stay true while the features arrive.
    /// </summary>
    public sealed unsafe class KlangV02BaseTests : KlangAuthoringFixture
    {
        private KlangEngine? _engine;

        [TearDown] public void DisposeEngine() => _engine?.Dispose();

        private KlangEngine Engine(KlangBackendMode backend, KlangBankSO? bank = null)
        {
            if (backend == KlangBackendMode.Native && KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is missing: run scripts/build-native.sh");
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = backend;
            config.sampleRate = 48000;
            KlangResult<KlangEngine> created = KlangEngine.Create(config, bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            return _engine = created.Value;
        }

        [Test] public void EveryFeatureAnswersAsItsCapabilitySays([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            KlangBackend api = engine.Api;
            ulong native = engine.NativeHandle;
            NativeSoundfieldConfig soundfield;
            NativeHdrConfig hdr;
            NativeEventRules rules;
            NativeModulatorDesc modulator;
            NativeStreamingConfig streaming;
            Answers(KlangAbi.KLANG_CAP_SOUNDFIELD, api.SoundfieldDefault(&soundfield));
            Answers(KlangAbi.KLANG_CAP_HDR, api.HdrDefault(&hdr));
            Answers(KlangAbi.KLANG_CAP_EVENT_INSTANCES, api.RulesDefault(&rules));
            Answers(KlangAbi.KLANG_CAP_EVENT_INSTANCES, api.GroupDefine(native, 1, 4, KlangAbi.KLANG_STEAL_OLDEST));
            Answers(KlangAbi.KLANG_CAP_MODULATION, api.ModulatorDefault(KlangAbi.KLANG_MODULATOR_LFO, &modulator));
            Answers(KlangAbi.KLANG_CAP_ENCODED_CLIPS, api.StreamingDefault(&streaming));
            Answers(KlangAbi.KLANG_CAP_PORTALS, api.ListenerRoom(native, 1));
            Answers(KlangAbi.KLANG_CAP_LIVE_TELEMETRY, api.SetLiveTelemetry(native, 0));
            Assert.That(api.ListenerRoom(0UL, 1), Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_ENGINE));
            Assert.That(api.SetLiveTelemetry(0UL, 0), Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_ENGINE));

            void Answers(uint capability, int status)
                => Assert.That(status == KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED, Is.EqualTo(!engine.Has(capability)), "capability 0x" + capability.ToString("x") + ", status " + status);
        }

        [Test] public void HdrAndPortalsAreRefusedWithoutTheirCapability([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            IKlangHdr hdr = engine;
            IKlangPortals portals = engine;
            if (!engine.Has(KlangAbi.KLANG_CAP_HDR))
            {
                Assert.That(hdr.SetHdr(KlangHdrSettings.Default).Error, Is.EqualTo(KlangError.NotImplemented));
                Assert.That(hdr.TryReadHdr(out _, out _), Is.False);
            }

            if (!engine.Has(KlangAbi.KLANG_CAP_PORTALS))
            {
                Assert.That(portals.SetPortal(default).Error, Is.EqualTo(KlangError.NotImplemented));
                Assert.That(portals.SetListenerRoom(1).Error, Is.EqualTo(KlangError.NotImplemented));
                Assert.That(portals.CopyPath(default, 0, new Vector3[6]), Is.Zero);
            }

            engine.Dispose();
            foreach (object target in new object[] { engine, KlangNullEngine.Instance })
            {
                Assert.That(((IKlangHdr)target).SetHdr(KlangHdrSettings.Default).Error, Is.EqualTo(KlangError.EngineNotRunning));
                Assert.That(((IKlangPortals)target).SetPortalOpenness(1, 0.5f).Error, Is.EqualTo(KlangError.EngineNotRunning));
                Assert.That(((IKlangPortals)target).SetRoom(default(KlangHandle), 1).Error, Is.EqualTo(KlangError.EngineNotRunning));
            }
        }

        [Test] public void ADestroyedClipEndsItsVoicesAndThenReportsItsRelease([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            KlangBackend api = engine.Api;
            ulong native = engine.NativeHandle;
            var samples = new float[48000];
            var desc = new NativeClipDesc
            {
                struct_size = (uint)sizeof(NativeClipDesc), format = KlangAbi.KLANG_FORMAT_F32, channels = 1, sample_rate = 48000, frame_count = 48000, user_data = 77,
            };
            ulong clip, again;
            fixed (float* pcm = samples)
            {
                Assert.That(api.ClipCreate(native, &desc, pcm, out clip), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
                NativeVoiceCommand command;
                api.VoiceDefault(&command);
                command.source = clip;
                command.loop_count = -1;
                Assert.That(api.Play(native, &command, null, out _), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
                Render(engine);
                Assert.That(api.ClipDestroy(native, clip), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
                Assert.That(api.ClipDestroy(native, clip), Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_HANDLE));
                Assert.That(api.Play(native, &command, null, out _), Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_HANDLE));
            }

            // In this order: the memory may go only when nothing reads it any more.
            var seen = new List<string>();
            NativeEvent* events = stackalloc NativeEvent[16];
            for (int block = 0; block < 20; block++)
            {
                Render(engine);
                api.Update(native);
                Assert.That(api.PollEvents(native, events, 16, out uint count), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
                for (uint i = 0; i < count; i++)
                {
                    if (events[i].kind == KlangAbi.KLANG_EVENT_VOICE_ENDED) seen.Add("ended " + events[i].detail);
                    if (events[i].kind == KlangAbi.KLANG_EVENT_CLIP_RELEASED) seen.Add("released " + events[i].user_data);
                }
            }

            Assert.That(seen, Is.EqualTo(new[] { "ended " + KlangAbi.KLANG_END_SOURCE_DESTROYED, "released 77" }));
            fixed (float* pcm = samples) Assert.That(api.ClipCreate(native, &desc, pcm, out again), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
            Assert.That(again, Is.Not.EqualTo(clip), "an old id must not find a new clip");
        }

        private static void Render(KlangEngine engine) => Assert.That(engine.RenderOffline(new float[1024], 2).IsOk);

        [Test] public void ACullIsAnEverydayResultWithItsOwnNumber()
        {
            Assert.That((int)KlangError.Culled, Is.EqualTo(55));
            KlangLog.Failure(KlangError.Culled, "Play");
            UnityEngine.TestTools.LogAssert.NoUnexpectedReceived();
        }

        // ---- Assets -----------------------------------------------------------------------------------------------

        /// <summary>Unity fills a field that a file does not have from the constructor. So a file of v0.1 has to mean the same as before.</summary>
        [Test] public void AnAssetFromVersion01OpensWithTheNewFeaturesOff()
        {
            var sound = New<KlangEventSO>("Old/Event");
            sound.audibilityCullDb = -20f;
            sound.modulators.Add(new KlangModulatorRoute { amount = 2f });
            OpensWithoutFields(sound, "audibilityCullDb", "maxDistance", "limitPerEmitter", "polyphonyGroup", "hdrLevelDb", "modulators");
            var mixer = New<KlangMixerSO>("Old/Mixer");
            mixer.hdr.Enabled = true;
            mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup());
            OpensWithoutFields(mixer, "hdr", "polyphonyGroups");
            var bank = New<KlangBankSO>("Old/Bank");
            bank.media.Add(new KlangMediaRule());
            OpensWithoutFields(bank, "media", "parameters");
        }

        private void OpensWithoutFields<T>(T asset, params string[] fields) where T : KlangAssetSO
        {
            string path = AssetDatabase.GetAssetPath(Save(asset, "Old" + typeof(T).Name)), text = File.ReadAllText(path);
            foreach (string field in fields)
            {
                // The line of the field and everything below it that is indented further.
                string without = Regex.Replace(text, @"^  " + field + @":[^\n]*\n(?:  (?: +|- )[^\n]*\n)*", "", RegexOptions.Multiline);
                Assert.That(without, Is.Not.EqualTo(text), typeof(T).Name + " does not save " + field);
                text = without;
            }

            File.WriteAllText(path, text);
            AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceUpdate);
            using var opened = new SerializedObject(AssetDatabase.LoadAssetAtPath<T>(path));
            using var neutral = new SerializedObject(Keep(ScriptableObject.CreateInstance<T>()));
            foreach (string field in fields)
                Assert.That(SerializedProperty.DataEquals(opened.FindProperty(field), neutral.FindProperty(field)), typeof(T).Name + "." + field + " is not at its default");
        }

        [Test] public void TheDefaultsOfTheNewFieldsDoWhatVersion01Did()
        {
            var sound = New<KlangEventSO>("Event");
            Assert.That((sound.audibilityCullDb, sound.maxDistance, sound.hdrLevelDb, sound.limitPerEmitter, sound.polyphonyGroup, sound.modulators.Count), Is.EqualTo((-144f, 0f, 0f, false, 0, 0)));
            Assert.That(new KlangBlendNode().linear, Is.False);
            var mixer = New<KlangMixerSO>("Mixer");
            Assert.That((mixer.hdr.Enabled, mixer.polyphonyGroups.Count), Is.EqualTo((false, 0)));
            var bank = New<KlangBankSO>("Bank");
            Assert.That((bank.media.Count, bank.parameters == null), Is.EqualTo((0, true)));
        }

        [Test] public void ACompiledEventCarriesItsLimits()
        {
            var bank = New<KlangBankSO>("Bank");
            KlangEventSO sound = FullEvent("Event");
            (sound.audibilityCullDb, sound.maxDistance, sound.hdrLevelDb, sound.limitPerEmitter, sound.polyphonyGroup) = (-60f, 40f, 12f, true, 3);
            ((KlangBlendNode)sound.nodes.Find(static node => node is KlangBlendNode)!).linear = true;
            bank.events.Add(sound);
            KlangResult<KlangCompiledBank> read = KlangCompiledBank.FromBytes(Compile(bank).ToBytes(), null);
            Assert.That(read.Error, Is.EqualTo(KlangError.None));
            KlangCompiledEvent row = read.Value.Events[0];
            Assert.That((row.AudibilityCullDb, row.MaxDistance, row.HdrLevelDb, row.LimitPerEmitter, row.PolyphonyGroup), Is.EqualTo((-60f, 40f, 12f, 1, 3)));
            Assert.That(read.Value.Blends[0].Linear, Is.EqualTo(1));
        }

        [Test] public void ABankNeedsTheModulatorsAndParametersItRefersTo()
        {
            var bank = New<KlangBankSO>("Bank");
            var sound = New<KlangEventSO>("Event");
            var modulator = New<KlangModulatorSO>("Modulators/Wind");
            sound.modulators.Add(new KlangModulatorRoute { modulator = modulator });
            sound.modulators.Add(new KlangModulatorRoute());
            bank.events.Add(sound);
            bank.parameters = New<KlangParametersSO>("Parameters");
            var assets = new List<KlangAssetSO>();
            bank.CollectAssets(assets);
            Assert.That(assets, Is.EquivalentTo(new KlangAssetSO[] { sound, modulator, bank.parameters }));
        }

        // ---- LiveLink ---------------------------------------------------------------------------------------------

        [Test] public void TheFrameHeaderHasNoPadding()
        {
            Assert.That(UnsafeUtility.SizeOf<KlangLinkHeader>(), Is.EqualTo(KlangLinkHeader.Size));
            uint magic = KlangLinkHeader.MagicValue;
            Assert.That(System.Text.Encoding.ASCII.GetString((byte*)&magic, 4), Is.EqualTo("KLNK"));
        }
    }
}
