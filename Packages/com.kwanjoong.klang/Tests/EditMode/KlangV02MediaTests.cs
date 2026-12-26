#nullable enable
using System;
using System.IO;
using System.Threading;
using Klang.Authoring;
using Klang.Editor.Baking;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;

namespace Klang.Tests
{
    public sealed class KlangV02MediaTests : KlangAuthoringFixture
    {
        [TestCase(0.5, KlangClipStorage.PcmInRam)]
        [TestCase(0.501, KlangClipStorage.AdpcmInRam)]
        [TestCase(10, KlangClipStorage.AdpcmInRam)]
        [TestCase(10.001, KlangClipStorage.VorbisStream)]
        public void AutoThresholds(double seconds, KlangClipStorage storage)
        {
            Assert.AreEqual(storage, KlangMediaBaker.Choose(seconds, KlangClipStorage.Auto));
            Assert.AreEqual(KlangClipStorage.PcmInRam, KlangMediaBaker.Choose(seconds, KlangClipStorage.OpusStream, true));
        }

        private KlangBankSO MakeBank(KlangClipStorage storage)
        {
            var bank = New<KlangBankSO>("G3/Bank");
            var sound = New<KlangEventSO>("G3/Event");
            var x = new float[48000];
            for (int i = 0; i < x.Length; i++) x[i] = 0.15f * Mathf.Sin(i * 0.06f);
            var clip = Keep(AudioClip.Create("Tone", 24000, 2, 48000, false));
            clip.SetData(x, 0);
            sound.AddNode(new KlangSampleNode { clip = clip });
            bank.events.Add(sound);
            bank.media.Add(new KlangMediaRule { clip = clip, storage = storage });
            return bank;
        }

        [TestCase(KlangClipStorage.PcmInRam)]
        [TestCase(KlangClipStorage.AdpcmInRam)]
        [TestCase(KlangClipStorage.VorbisStream)]
        [TestCase(KlangClipStorage.OpusStream)]
        public void BakeLoadPlayAndRelease(KlangClipStorage storage)
        {
            var bank = MakeBank(storage);
            var compiled = KlangBankCompiler.Compile(bank).Value;
            var report = new KlangReport();
            string binary = Path.Combine(Output, KlangBankFiles.FileName(bank.Id));
            string file = Path.ChangeExtension(binary, KlangBankFiles.MediaExtension);
            Assert.AreEqual(KlangError.None, KlangMediaBaker.Bake(bank, compiled, Output, report), Describe(report));
            Assert.AreEqual(storage, compiled.Media[0].Storage);
            var bytes = File.ReadAllBytes(file);
            Assert.AreEqual(KlangError.None, KlangMediaBaker.Bake(bank, compiled, Output, report));
            CollectionAssert.AreEqual(bytes, File.ReadAllBytes(file));
            File.WriteAllBytes(binary, compiled.ToBytes());
            var read = KlangBankFiles.Read(binary, bank);
            Assert.AreEqual(KlangError.None, read.Error);
            Assert.AreEqual(0, read.Value.MediaSource!.Rows[0].Offset % 16);
            var cfg = KlangEngineConfig.Default;
            cfg.backend = KlangBackendMode.Native;
            cfg.output = KlangOutputMode.Offline;
            cfg.sampleRate = 48000;
            using var engine = KlangEngine.Create(cfg).Value;
            if (!engine.Has(KlangAbi.KLANG_CAP_ENCODED_CLIPS)) Assert.Ignore("Rebuild the native plugin with G3");
            var loader = new KlangDirectBankLoader(engine, read.Value);
            var ticket = loader.Begin(bank.Id).Value;
            var request = new KlangPlayRequest(bank.events[0].Id);
            Assert.AreEqual(KlangError.BankNotLoaded, engine.Play(request).Error);
            var block = new float[512];
            Wait(loader, ticket, engine, block, KlangLoadState.Ready);
            Assert.IsTrue(engine.Play(request).IsOk);
            float peak = 0;
            for (int i = 0; i < 16; i++)
            {
                engine.RenderOffline(block, 2);
                foreach (float sample in block) peak = Mathf.Max(peak, Mathf.Abs(sample));
                engine.Update();
            }
            Assert.Greater(peak, 0.01f);
            Assert.IsTrue(loader.Release(ticket).IsOk);
            Wait(loader, ticket, engine, block, KlangLoadState.Released);
            var next = loader.Begin(bank.Id).Value;
            Assert.AreEqual(KlangError.StaleHandle, loader.Release(ticket).Error);
            Assert.IsTrue(loader.Release(next).IsOk);
            Wait(loader, next, engine, block, KlangLoadState.Released);
            Assert.AreEqual(0, engine.StreamUnderruns);
            bytes[48] = 1; // offset is no longer aligned
            File.WriteAllBytes(file, bytes);
            Assert.AreEqual(KlangError.CorruptAsset, KlangBankFiles.Read(binary, bank).Error);
        }

        private static void Wait(IKlangBankLoader loader, KlangBankTicket ticket, KlangEngine engine, float[] block, KlangLoadState until)
        {
            for (int i = 0; i < 500; i++)
            {
                engine.RenderOffline(block, 2);
                engine.Update();
                var state = loader.Poll(ticket, out _, out var error);
                Assert.AreEqual(KlangError.None, error);
                if (state == until) return;
                Thread.Sleep(1);
            }
            Assert.Fail("No transition to " + until);
        }

        [Test] public void BorrowedTextAssetsDrainBeforeRelease()
        {
            var bank = MakeBank(KlangClipStorage.OpusStream);
            var compiled = KlangBankCompiler.Compile(bank).Value;
            Assert.AreEqual(KlangError.None, KlangMediaBaker.Bake(bank, compiled, Output, new KlangReport()));
            string file = Path.Combine(Output, Path.ChangeExtension(KlangBankFiles.FileName(bank.Id), KlangBankFiles.MediaExtension));
            string binary = Root + "/bank.bytes", media = Root + "/media.bytes";
            File.WriteAllBytes(binary, compiled.ToBytes());
            File.Copy(file, media);
            UnityEditor.AssetDatabase.ImportAsset(binary);
            UnityEditor.AssetDatabase.ImportAsset(media);
            var pair = KlangBankFiles.Read(UnityEditor.AssetDatabase.LoadAssetAtPath<TextAsset>(binary), UnityEditor.AssetDatabase.LoadAssetAtPath<TextAsset>(media));
            Assert.IsTrue(pair.IsOk);
            Assert.IsNull(pair.Value.Clips[0]);
            var cfg = KlangEngineConfig.Default;
            cfg.output = KlangOutputMode.Offline;
            cfg.backend = KlangBackendMode.Native;
            cfg.sampleRate = 48000;
            using var engine = KlangEngine.Create(cfg).Value;
            Assert.IsTrue(engine.Has(KlangAbi.KLANG_CAP_ENCODED_CLIPS));
            var load = engine.BeginMedia(pair.Value).Value;
            bool released = false;
            load.Released = () => released = true;
            var block = new float[512];
            for (int i = 0; i < 500 && load.State == KlangLoadState.Loading; i++)
            {
                engine.RenderOffline(block, 2); engine.Update(); Thread.Sleep(1);
            }
            Assert.AreEqual(KlangLoadState.Ready, load.State);
            Assert.IsTrue(engine.Play(new KlangPlayRequest(bank.events[0].Id)).IsOk);
            engine.RenderOffline(block, 2);
            engine.ReleaseMedia(load);
            Assert.IsFalse(released);
            for (int i = 0; i < 500 && !released; i++)
            {
                engine.RenderOffline(block, 2); engine.Update(); Thread.Sleep(1);
            }
            Assert.IsTrue(released);
            Assert.AreEqual(KlangLoadState.Released, load.State);
        }

        [Test] public void AutoFallsBackForBroadbandNoise()
        {
            var bank = MakeBank(KlangClipStorage.Auto);
            var clip = Keep(AudioClip.Create("Noise", 25000, 1, 48000, false));
            var random = new System.Random(145);
            var samples = new float[25000];
            for (int i = 0; i < samples.Length; i++) samples[i] = (float)random.NextDouble() - 0.5f;
            clip.SetData(samples, 0);
            ((KlangSampleNode)bank.events[0].nodes[0]).clip = bank.media[0].clip = clip;
            var compiled = KlangBankCompiler.Compile(bank).Value;
            var report = new KlangReport();
            Assert.AreEqual(KlangError.None, KlangMediaBaker.Bake(bank, compiled, Output, report));
            Assert.AreEqual(KlangClipStorage.PcmInRam, compiled.Media[0].Storage);
            Assert.Greater(report.WarningCount, 0);
        }
    }
}
