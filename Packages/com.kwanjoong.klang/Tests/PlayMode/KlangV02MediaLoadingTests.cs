#nullable enable
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using Klang.Authoring;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>Run the native prepare_u9 target first. Set KLANG_U9_FIXTURES in the Editor or the test player.</summary>
    public sealed class KlangV02MediaLoadingTests
    {
        private static void MakeBlob(KlangCompiledBank bank, string path, string fixtures)
        {
            const int count = 214;
            bank._clips = new AudioClip?[count];
            bank._media = new KlangCompiledMedia[count];
            var rows = new KlangMediaRow[count];
            var shortClip = new byte[960 * 4];
            using var stream = File.Create(path);
            stream.Position = KlangMediaSource.Header + count * KlangMediaSource.Stride;
            for (int i = 0; i < count; i++)
            {
                ulong frames = i < 8 ? 8228571UL : i < 14 ? 8228572UL : 960UL;
                var storage = i < 14 ? KlangClipStorage.OpusStream : KlangClipStorage.PcmInRam;
                stream.Position = (stream.Position + 15) & ~15L;
                ulong offset = (ulong)stream.Position;
                if (i >= 14) stream.Write(shortClip, 0, shortClip.Length);
                else
                {
                    using var file = File.OpenRead(Path.Combine(fixtures, frames + ".ogg"));
                    file.CopyTo(stream);
                }
                bank._media[i] = new KlangCompiledMedia { Clip = i, Storage = storage, KilobitsPerSecond = i < 14 ? 128 : 0 };
                rows[i] = new KlangMediaRow
                {
                    Clip = i, Channels = i < 14 ? 2 : 1, Storage = (int)storage, Frames = frames, Rate = 48000,
                    Offset = offset, Bytes = (ulong)stream.Position - offset, LoopEnd = frames, RmsDb = -18
                };
            }
            stream.Position = 0;
            using var writer = new BinaryWriter(stream);
            writer.Write(KlangMediaSource.Magic); writer.Write(1); writer.Write(count); writer.Write(KlangMediaSource.Stride);
            writer.Write(bank.Id.Value); writer.Write(stream.Length);
            stream.Write(MemoryMarshal.AsBytes(rows.AsSpan()));
        }

        [Test] public unsafe void FortyMinutesFiftyCycles()
        {
            string fixtures = Environment.GetEnvironmentVariable("KLANG_U9_FIXTURES");
            if (string.IsNullOrEmpty(fixtures)) Assert.Ignore("Requires prepare_u9 and KLANG_U9_FIXTURES");
            string path = Path.Combine(Application.temporaryCachePath, Guid.NewGuid().ToString("N") + ".klangmedia");
            var primary = ScriptableObject.CreateInstance<KlangBankSO>();
            var track = ScriptableObject.CreateInstance<KlangMusicTrackSO>();
            var additional = ScriptableObject.CreateInstance<KlangBankSO>();
            var sound = ScriptableObject.CreateInstance<KlangEventSO>();
            var tone = AudioClip.Create("U9", 96000, 1, 48000, false);
            try
            {
                primary.SetKey("U9/Main"); additional.SetKey("U9/Media");
                track.SetKey("U9/Bed"); sound.SetKey("U9/Stream");
                var samples = new float[96000];
                for (int i = 0; i < samples.Length; i++) samples[i] = 0.05f * Mathf.Sin(i * 2 * Mathf.PI * 220f / 48000);
                tone.SetData(samples, 0);
                track.stems.Add(new KlangMusicTrackSO.Stem { name = "Bed" });
                track.segments.Add(new KlangMusicTrackSO.Segment { name = "Loop", bars = 1, loop = true, clips = { tone } });
                primary.music.Add(track);
                sound.AddNode(new KlangSampleNode { clip = tone });
                additional.events.Add(sound);
                var compiled = KlangBankCompiler.Compile(additional).Value;
                MakeBlob(compiled, path, fixtures);
                Assert.AreEqual(KlangError.None, KlangMediaSource.Attach(compiled, path, null));
                var config = KlangEngineConfig.Default;
                config.output = KlangOutputMode.Offline;
                config.backend = KlangBackendMode.Native;
                config.sampleRate = 48000;
                config.maxClips = 215; // no room even for one leaked id
                using var engine = KlangEngine.Create(config, primary).Value;
                Assert.IsTrue(engine.PlayTrack(track.Id).IsOk);
                var loader = new KlangDirectBankLoader(engine, compiled);
                var block = new float[512];
                long max = 0, maxBegin = 0, maxRelease = 0;
                ulong mediaBytes = 0;
                int frames = 0;
                var request = new KlangPlayRequest(sound.Id);
                for (int cycle = -1; cycle < 50; cycle++)
                {
                    long t = Stopwatch.GetTimestamp();
                    var started = loader.Begin(additional.Id);
                    if (cycle >= 0) maxBegin = Math.Max(maxBegin, Stopwatch.GetTimestamp() - t);
                    Assert.IsTrue(started.IsOk, started.Error.ToString());
                    bool releasing = false;
                    int passes = 0;
                    while (true)
                    {
                        Assert.Less(++passes, 1000);
                        engine.RenderOffline(block, 2);
                        t = Stopwatch.GetTimestamp();
                        engine.Update();
                        var state = loader.Poll(started.Value, out _, out var error);
                        if (cycle >= 0) max = Math.Max(max, Stopwatch.GetTimestamp() - t);
                        frames++;
                        Assert.AreEqual(KlangError.None, error);
                        if (state == KlangLoadState.Released) break;
                        if (state == KlangLoadState.Ready && !releasing)
                        {
                            NativeEngineStats stats;
                            if (engine.Api.Stats(engine.NativeHandle, &stats) == 0) mediaBytes = Math.Max(mediaBytes, stats.media_bytes);
                            Assert.IsTrue(engine.Play(request).IsOk);
                            engine.RenderOffline(block, 2);
                            t = Stopwatch.GetTimestamp();
                            var released = loader.Release(started.Value);
                            if (cycle >= 0) maxRelease = Math.Max(maxRelease, Stopwatch.GetTimestamp() - t);
                            Assert.IsTrue(released.IsOk);
                            releasing = true;
                        }
                        Thread.Sleep(2);
                    }
                    Assert.AreEqual(0, engine.ClipsLoading);
                    float peak = 0;
                    foreach (float x in block) peak = Mathf.Max(peak, Mathf.Abs(x));
                    Assert.Greater(peak, 0.005f, "the other bank's music must keep playing");
                }
                double us = 1e6 / Stopwatch.Frequency;
                UnityEngine.Debug.Log($"U9 cycles=50 frames={frames} update_max_us={max * us:F2} begin_max_us={maxBegin * us:F2} release_max_us={maxRelease * us:F2} underruns={engine.StreamUnderruns} media_bytes={(mediaBytes == 0 ? "requires G6" : mediaBytes.ToString())}");
                Assert.LessOrEqual(mediaBytes, 8000000UL + 200 * 960 * 4);
                Assert.AreEqual(0, engine.StreamUnderruns);
                Assert.LessOrEqual(Math.Max(max, Math.Max(maxBegin, maxRelease)) * us, 1000);
            }
            finally
            {
                File.Delete(path);
                Object.DestroyImmediate(primary);
                Object.DestroyImmediate(track);
                Object.DestroyImmediate(additional);
                Object.DestroyImmediate(sound);
                Object.DestroyImmediate(tone);
            }
        }
    }
}
