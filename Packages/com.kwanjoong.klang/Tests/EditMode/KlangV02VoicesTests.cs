#nullable enable
using System;
using Klang.Native;
using NUnit.Framework;

namespace Klang.Tests
{
    /// <summary>How many voices may sound at the same time. v0.2 allows 256 instead of 128, and still starts with 64.</summary>
    public sealed unsafe class KlangV02VoicesTests
    {
        private KlangEngine? _engine;

        [TearDown] public void DisposeEngine() => _engine?.Dispose();

        private KlangEngine Engine(KlangBackendMode backend, int realVoices)
        {
            if (backend == KlangBackendMode.Native && KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is missing: run scripts/build-native.sh");
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = backend;
            config.sampleRate = 48000;
            config.maxRealVoices = realVoices;
            KlangResult<KlangEngine> created = KlangEngine.Create(config);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            return _engine = created.Value;
        }

        [Test] public void AnEngineStartsWith64RealVoices()
        {
            Assert.That(KlangEngineConfig.Default.maxRealVoices, Is.EqualTo(64));
            Assert.That(default(KlangEngineConfig).Sanitized().maxRealVoices, Is.EqualTo(64));
        }

        [TestCase(1, 512, 64)]
        [TestCase(128, 512, 128)]
        [TestCase(200, 512, 200)]
        [TestCase(256, 512, 256)]
        [TestCase(1000, 512, 256)]
        [TestCase(256, 100, 100)]
        public void TheLimitIs256AndNeverMoreThanThereAreVoices(int asked, int voices, int expected)
        {
            KlangEngineConfig config = KlangEngineConfig.Default;
            (config.maxRealVoices, config.maxVirtualVoices) = (asked, voices);
            Assert.That(config.Sanitized().maxRealVoices, Is.EqualTo(expected));
        }

        [Test] public void BothBackendsAcceptAnyNumberInTheRange([Values(KlangBackendMode.Silent, KlangBackendMode.Native)] KlangBackendMode mode, [Values(64, 129, 256)] int real)
            => Assert.That(Engine(mode, real).RenderOffline(new float[1024], 2).IsOk);

        [Test] public void AsManyVoicesSoundAsTheConfigurationSays([Values(64, 128, 256)] int real)
        {
            KlangEngine engine = Engine(KlangBackendMode.Native, real);
            var samples = new float[4800];
            for (int i = 0; i < samples.Length; i++) samples[i] = 0.01f * MathF.Sin(i * MathF.PI / 40f);
            var desc = new NativeClipDesc
            {
                struct_size = (uint)sizeof(NativeClipDesc), format = KlangAbi.KLANG_FORMAT_F32, channels = 1, sample_rate = 48000, frame_count = (ulong)samples.Length,
            };
            ulong clip;
            fixed (float* pcm = samples) Assert.That(engine.Api.ClipCreate(engine.NativeHandle, &desc, pcm, out clip), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
            NativeVoiceCommand command;
            engine.Api.VoiceDefault(&command);
            command.source = clip;
            command.loop_count = -1;
            command.lowpass_hz = 4000f;
            for (int i = 0; i < real + 20; i++) Assert.That(engine.Api.Play(engine.NativeHandle, &command, null, out _), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));

            var audio = new float[2 * 4800];
            Assert.That(engine.RenderOffline(audio, 2).IsOk);
            engine.PollTelemetry();
            Assert.That(engine.TryReadStats(out KlangEngineStats stats));
            Assert.That((stats.RealVoices, stats.VirtualVoices, stats.SanitizedSamples), Is.EqualTo((real, 20, 0L)));
            Assert.That(audio, Has.Some.GreaterThan(0.1f));
            Assert.That(audio, Has.All.InRange(-1f, 1f));
        }
    }
}
