#nullable enable
using System;
using System.IO;
using System.Text.RegularExpressions;
using Klang.Editor.Hrtf;
using Klang.Native;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;

namespace Klang.Tests
{
    /// <summary>
    /// The sound field and measured heads from C#. The native tests are about the sound; these are about settings, files and
    /// what happens when something does not fit. They also pass with a library that does not have the feature yet.
    /// </summary>
    public sealed unsafe class KlangV02SoundfieldTests : KlangAuthoringFixture
    {
        private const float Radius = 0.093f;
        private KlangEngine? _engine;

        [TearDown] public void DisposeEngine() => _engine?.Dispose();

        private KlangEngine Engine(KlangBackendMode backend, int order = 0, int sampleRate = 48000)
        {
            if (backend == KlangBackendMode.Native && KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is missing: run scripts/build-native.sh");
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = backend;
            config.sampleRate = sampleRate;
            config.soundfieldOrder = order;
            _engine?.Dispose();
            KlangResult<KlangEngine> created = KlangEngine.Create(config);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            return _engine = created.Value;
        }

        private static bool Supports(KlangEngine engine)
        {
            if (engine.Has(KlangAbi.KLANG_CAP_SOUNDFIELD | KlangAbi.KLANG_CAP_HRTF_TABLE)) return true;
            // Off is what an old library does anyway.
            KlangSoundfieldSettings settings = KlangSoundfieldSettings.Default;
            Assert.That(engine.SetSoundfield(settings).Error, Is.EqualTo(KlangError.NotImplemented));
            Assert.That(engine.SetHead(Table(48000, 2)).Error, Is.EqualTo(KlangError.NotImplemented));
            settings.Order = 0;
            Assert.That(engine.SetSoundfield(settings).IsOk);
            return false;
        }

        /// <summary>A .klhr file of two ears that hear the front only.</summary>
        private static byte[] Table(int sampleRate, int order, int taps = 64, float latency = 40f)
        {
            int channels = (order + 1) * (order + 1);
            using var stream = new MemoryStream();
            using var writer = new BinaryWriter(stream);
            writer.Write(new[] { (byte)'K', (byte)'L', (byte)'H', (byte)'R' });
            foreach (int number in new[] { 1, sampleRate, order, taps, 0 }) writer.Write(number);
            writer.Write(latency);
            writer.Write(Radius);
            writer.Write(new byte[32]);
            for (int i = 0; i < 2 * channels * taps; i++) writer.Write(i % (channels * taps) == 40 ? 0.5f : 0f);
            return stream.ToArray();
        }

        private static byte[] Join(params byte[][] parts)
        {
            using var stream = new MemoryStream();
            foreach (byte[] part in parts) stream.Write(part, 0, part.Length);
            return stream.ToArray();
        }

        [Test] public void ItIsOffUntilSomebodyAsksForIt([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            Assert.That(engine.Soundfield.Order, Is.Zero);
            Assert.That((engine.Soundfield.FilterTaps, engine.Soundfield.DirectVoices, engine.Soundfield.ReflectionVoices), Is.EqualTo((128, 8, 64)));
            Assert.That(engine.TryReadStats(out KlangEngineStats before));
            if (!Supports(engine)) return;
            KlangSoundfieldSettings settings = KlangSoundfieldSettings.Default;
            Assert.That(engine.SetSoundfield(settings).IsOk);
            Assert.That(engine.Soundfield, Is.EqualTo(settings));
            Assert.That(engine.TryReadStats(out KlangEngineStats after));
            if (mode == KlangBackendMode.Native) Assert.That(after.NativeBytes - before.NativeBytes, Is.InRange(1, 479_232), "the budget of the first use");
        }

        [Test] public void TheConfigurationSwitchesItOnFromTheStart([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode, [Values(1, 2)] int order)
        {
            bool supported = Engine(mode).Has(KlangAbi.KLANG_CAP_SOUNDFIELD);
            if (!supported) LogAssert.Expect(LogType.Warning, new Regex("sound field returned NotImplemented"));
            KlangEngine engine = Engine(mode, order);
            Assert.That(engine.Soundfield.Order, Is.EqualTo(order));
            if (!supported) return;
            // Only an engine with this order takes such a table.
            byte[] table = Table(48000, order);
            Assert.That(KlangHeadFile.Find(table, 48000, (uint)order, out KlangHeadTable found), Is.EqualTo(KlangError.None));
            fixed (byte* bytes = table)
            {
                Assert.That(engine.Api.SetHrtfTable(engine.NativeHandle, &found.Desc, (float*)(bytes + found.Offset), found.Count), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
                Assert.That(engine.Api.SetHrtfTable(engine.NativeHandle, &found.Desc, (float*)(bytes + found.Offset), found.Count - 1), Is.EqualTo(KlangAbi.KLANG_STATUS_INVALID_ARGUMENT));
            }
        }

        [Test] public void SettingsOutOfRangeChangeNothing([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            if (!Supports(engine)) return;
            KlangSoundfieldSettings good = KlangSoundfieldSettings.Default;
            good.DirectVoices = 3;
            Assert.That(engine.SetSoundfield(good).IsOk);
            foreach (Func<KlangSoundfieldSettings, KlangSoundfieldSettings> edit in new Func<KlangSoundfieldSettings, KlangSoundfieldSettings>[]
            {
                static s => { s.Order = 3; return s; },
                static s => { s.Order = -1; return s; },
                static s => { s.FilterTaps = 100; return s; },
                static s => { s.DirectVoices = 33; return s; },
                static s => { s.ReflectionVoices = 257; return s; },
                static s => { s.ReflectionVoices = -1; return s; },
                static s => { s.Decoder = (KlangSoundfieldDecoder)2; return s; },
            })
            {
                Assert.That(engine.SetSoundfield(edit(good)).Error, Is.EqualTo(KlangError.InvalidArgument));
                Assert.That(engine.Soundfield, Is.EqualTo(good));
            }

            engine.Dispose();
            Assert.That(engine.SetSoundfield(good).Error, Is.EqualTo(KlangError.EngineNotRunning));
            Assert.That(engine.SetHead((TextAsset?)null).Error, Is.EqualTo(KlangError.EngineNotRunning));
        }

        [Test] public void AHeadHasToFitTheDeviceAndTheOrder([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode)
        {
            KlangEngine engine = Engine(mode);
            if (!Supports(engine)) return;
            byte[] both = Join(Table(44100, 2), Table(48000, 1), Table(48000, 2, 128));
            // Off: it waits. Then it is there for either order.
            Assert.That(engine.SetHead(both).IsOk);
            KlangSoundfieldSettings settings = KlangSoundfieldSettings.Default;
            foreach (int order in new[] { 2, 1, 0, 1 })
            {
                settings.Order = order;
                Assert.That(engine.SetSoundfield(settings).Error, Is.EqualTo(KlangError.None), "order " + order);
                Render(engine, 2); // a field that is off gives its memory back in the second block
            }

            Assert.That(engine.SetHead(Table(44100, 1)).Error, Is.EqualTo(KlangError.UnsupportedFormat));
            Assert.That(engine.SetHead(Table(48000, 2)).Error, Is.EqualTo(KlangError.UnsupportedFormat));
            Assert.That(engine.SetHead(Table(48000, 1)).IsOk);
            settings.Order = 2;
            Assert.That(engine.SetSoundfield(settings).Error, Is.EqualTo(KlangError.UnsupportedFormat), "the head has no table of this order");
            Assert.That(engine.Soundfield.Order, Is.EqualTo(2), "but the field is on, with the built-in head");
            Assert.That(engine.SetHead((TextAsset?)null).IsOk);
            settings.Order = 1;
            Assert.That(engine.SetSoundfield(settings).IsOk);
            Render(engine, 40);
        }

        [Test] public void AHeadThatFoundTheQueueFullIsSentAgain()
        {
            KlangEngine engine = Engine(KlangBackendMode.Native);
            if (!Supports(engine)) return;
            KlangSoundfieldSettings settings = KlangSoundfieldSettings.Default;
            Assert.That(engine.SetSoundfield(settings).IsOk);
            uint builtIn = Latency(engine);
            byte[] head = Join(Table(48000, 1, latency: 24f), Table(48000, 2, latency: 8f));
            Assert.That(engine.SetHead(head).IsOk);
            Assert.That(builtIn - Latency(engine), Is.EqualTo(32));
            Assert.That(engine.SetHead(head).IsOk);

            // Three changes wait for the audio thread, which takes four at a time. The field is the last one that fits.
            settings.Order = 1;
            Assert.That(engine.SetSoundfield(settings).Error, Is.EqualTo(KlangError.CommandQueueFull));
            Assert.That(engine.Soundfield, Is.EqualTo(settings));
            Assert.That(Latency(engine), Is.EqualTo(builtIn));
            Render(engine, 1);
            Assert.That(engine.SetSoundfield(settings).Error, Is.EqualTo(KlangError.None));
            Assert.That(builtIn - Latency(engine), Is.EqualTo(16));
            Render(engine, 1);
        }

        private static uint Latency(KlangEngine engine)
        {
            NativeEngineInfo info;
            Assert.That(engine.Api.Info(engine.NativeHandle, &info), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
            return info.latency_frames;
        }

        private static void Render(KlangEngine engine, int blocks)
        {
            var samples = new float[1024];
            for (; blocks > 0; blocks--)
            {
                Assert.That(engine.RenderOffline(samples, 2).IsOk);
                engine.Update();
            }
        }

        [Test] public void DamagedFilesAreRefusedAsAWhole()
        {
            KlangEngine engine = Engine(KlangBackendMode.Silent, 2);
            byte[] good = Join(Table(48000, 2), Table(44100, 2));
            Assert.That(engine.SetHead(good).IsOk);
            for (int length = 1; length < good.Length; length += 97)
            {
                if (length == good.Length / 2) continue; // the first table alone is fine
                Assert.That(engine.SetHead(good.AsSpan(0, length)).Error, Is.EqualTo(KlangError.InvalidArgument), length + " bytes");
            }

            // Magic, format, order, taps, flags, latency and radius.
            foreach ((int at, byte value) in new (int, byte)[] { (0, 0), (4, 2), (12, 3), (12, 0), (16, 65), (20, 2), (27, 0xff), (31, 0x7f) })
            {
                byte[] bad = (byte[])good.Clone();
                bad[at] = value;
                Assert.That(engine.SetHead(bad).Error, Is.EqualTo(KlangError.InvalidArgument), "byte " + at);
            }

            byte[] infinite = (byte[])good.Clone();
            (infinite[66], infinite[67]) = (0x80, 0x7f);
            Assert.That(engine.SetHead(infinite).Error, Is.EqualTo(KlangError.InvalidArgument));
        }

        // ---- Import -----------------------------------------------------------------------------------------------

        private static T? Import<T>(string name, byte[] bytes) where T : UnityEngine.Object
        {
            string path = Root + "/" + name;
            File.WriteAllBytes(path, bytes);
            AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceSynchronousImport);
            return AssetDatabase.LoadAssetAtPath<T>(path);
        }

        [Test] public void AHeadFileBecomesAnAsset()
        {
            byte[] tables = Join(Table(44100, 1), Table(48000, 2));
            TextAsset? head = Import<TextAsset>("Head.klhr", tables);
            Assert.That(head, Is.Not.Null);
            Assert.That(head!.bytes, Is.EqualTo(tables));
            Assert.That(head.name, Is.EqualTo("Head"));
            Assert.That(Engine(KlangBackendMode.Silent, 2).SetHead(head).IsOk);
            ShowInspector(Root + "/Head.klhr");

            LogAssert.Expect(LogType.Error, new Regex("Broken.klhr is damaged"));
            Assert.That(Import<TextAsset>("Broken.klhr", tables.AsSpan(0, 1000).ToArray()), Is.Null);
        }

        [Test] public void ASofaFileBecomesTablesForEveryDevice()
        {
            string package = Path.GetDirectoryName(Path.GetFullPath(FileUtil.GetPhysicalPath("Packages/com.kwanjoong.klang/package.json")))!;
            string source = Path.Combine(package, "../../native/klang-bake/src/hrtf/head.sofa");
            if (!KlangBakeTool.Exists) Assert.Ignore("klang-bake is missing: run scripts/build-native.sh --tools");
            if (!File.Exists(source)) Assert.Ignore("this copy of the package comes without the native sources");
            TextAsset? head = Import<TextAsset>("Measured.sofa", File.ReadAllBytes(source));
            Assert.That(head, Is.Not.Null);
            byte[] tables = head!.bytes;
            foreach (uint rate in new uint[] { 44100, 48000 })
            {
                foreach (uint order in new uint[] { 1, 2 })
                {
                    Assert.That(KlangHeadFile.Find(tables, rate, order, out KlangHeadTable table), Is.EqualTo(KlangError.None), rate + " Hz, order " + order);
                    Assert.That(table.Desc.taps, Is.EqualTo(128));
                    Assert.That(table.Desc.head_radius_m, Is.EqualTo(0.095f).Within(0.004f));
                }
            }

            Assert.That(KlangHeadFile.Find(tables, 96000, 2, out _), Is.EqualTo(KlangError.UnsupportedFormat));
            Assert.That(Engine(KlangBackendMode.Silent, 2).SetHead(head).IsOk);
            ShowInspector(Root + "/Measured.sofa");

            LogAssert.Expect(LogType.Error, new Regex("not a SOFA file"));
            Assert.That(Import<TextAsset>("Text.sofa", new byte[4096]), Is.Null);
        }

        private static void ShowInspector(string path)
        {
            UnityEditor.Editor editor = UnityEditor.Editor.CreateEditor(AssetImporter.GetAtPath(path));
            try { Assert.That(editor, Is.InstanceOf<KlangHeadEditor>()); }
            finally { UnityEngine.Object.DestroyImmediate(editor); }
        }
    }
}
