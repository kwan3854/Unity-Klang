#nullable enable
using System;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using Klang.Authoring;
using Klang.Editor.Baking;
using NUnit.Framework;
using UnityEditor.PackageManager;
using UnityEngine;

namespace Klang.Tests
{
    public sealed class KlangCorpusTests : KlangAuthoringFixture
    {
        // Read the manifest PCM16 files directly. Unity import settings must not
        // resample or normalize the reference before it reaches the real baker.
        [Test]
        public void AutoStoresTheFullPlaygroundAtOrAbove25Db()
        {
            string root = PackageInfo.FindForAssembly(typeof(KlangMediaBaker).Assembly).resolvedPath;
            string[] files = Directory.GetFiles(Path.Combine(root, "Samples~/FoleyPlayground/Audio"), "*.wav");
            Assert.AreEqual(57, files.Length);
            Array.Sort(files, StringComparer.Ordinal);
            var bank = New<KlangBankSO>("Corpus/Bank");
            foreach (string file in files)
            {
                var wav = File.ReadAllBytes(file);
                int channels = BitConverter.ToUInt16(wav, 22);
                Assert.AreEqual(1, BitConverter.ToUInt16(wav, 20));
                Assert.AreEqual(48000, BitConverter.ToInt32(wav, 24));
                Assert.AreEqual(16, BitConverter.ToUInt16(wav, 34));
                Assert.AreEqual(wav.Length - 44, BitConverter.ToInt32(wav, 40));
                var pcm = new float[(wav.Length - 44) / 2];
                for (int i = 0; i < pcm.Length; i++) pcm[i] = BitConverter.ToInt16(wav, 44 + 2 * i) / 32768f;
                string name = Path.GetFileNameWithoutExtension(file);
                var clip = Keep(AudioClip.Create(name, pcm.Length / channels, channels, 48000, false));
                Assert.IsTrue(clip.SetData(pcm, 0));
                var sound = New<KlangEventSO>("Corpus/" + name);
                sound.AddNode(new KlangSampleNode { clip = clip });
                bank.events.Add(sound);
            }

            var compiled = KlangBankCompiler.Compile(bank).Value;
            var report = new KlangReport();
            var error = KlangMediaBaker.Bake(bank, compiled, Output, report);
            Assert.AreEqual(KlangError.None, error, Describe(report));
            string fileName = Path.ChangeExtension(KlangBankFiles.FileName(bank.Id), KlangBankFiles.MediaExtension);
            string media = Path.Combine(Output, fileName);
            Assert.AreEqual(KlangError.None, KlangMediaSource.Attach(compiled, media, null));
            var bytes = File.ReadAllBytes(media);
            int direct = 0, fallback = 0, retained = 0;
            double min = double.PositiveInfinity;
            var rows = compiled.MediaSource!.Rows;
            Assert.AreEqual(57, rows.Length);
            foreach (var row in rows)
            {
                var clip = compiled.Clips[row.Clip]!;
                var pcm = new float[clip.samples * clip.channels];
                Assert.IsTrue(clip.GetData(pcm, 0));
                var payload = bytes.AsSpan(checked((int)row.Offset), checked((int)row.Bytes));
                if (row.Storage == (int)KlangClipStorage.PcmInRam)
                {
                    Assert.IsTrue(payload.SequenceEqual(MemoryMarshal.AsBytes(pcm.AsSpan())), clip.name);
                    if (clip.samples <= clip.frequency / 2) { direct++; continue; }
                    string prefix = clip.name + " stored as PCM because ADPCM SNR was ";
                    bool warned = false;
                    foreach (var issue in report.Issues)
                    {
                        if (!issue.Message.StartsWith(prefix, StringComparison.Ordinal)) continue;
                        var value = issue.Message.Substring(prefix.Length, issue.Message.Length - prefix.Length - 3);
                        var score = double.Parse(value, CultureInfo.InvariantCulture);
                        warned = issue.Severity == KlangSeverity.Warning && double.IsFinite(score) && score < 25;
                    }
                    Assert.IsTrue(warned, clip.name);
                    fallback++;
                    continue;
                }
                Assert.AreEqual((int)KlangClipStorage.AdpcmInRam, row.Storage);
                Assert.Greater(clip.samples, clip.frequency / 2);
                double snr = DecodeSnr(payload, pcm, row.Channels);
                Assert.GreaterOrEqual(snr, 25, clip.name);
                min = Math.Min(min, snr);
                retained++;
            }
            TestContext.WriteLine($"N10.1c Auto min {min:F6} dB, PCM {direct}, fallback {fallback}, ADPCM {retained}");
            Assert.AreEqual((28, 7, 22), (direct, fallback, retained));
            Assert.AreEqual(fallback, report.WarningCount);
        }

        private static readonly int[] Step = {
            7,8,9,10,11,12,13,14,16,17,19,21,23,25,28,31,34,37,41,45,50,55,60,66,73,80,88,97,
            107,118,130,143,157,173,190,209,230,253,279,307,337,371,408,449,494,544,598,658,724,
            796,876,963,1060,1166,1282,1411,1552,1707,1878,2066,2272,2499,2749,3024,3327,3660,
            4026,4428,4871,5358,5894,6484,7132,7845,8630,9493,10442,11487,12635,13899,15289,
            16818,18500,20350,22385,24623,27086,29794,32767
        };
        private static readonly int[] Index = { -1, -1, -1, -1, 2, 4, 6, 8 };

        private static double DecodeSnr(ReadOnlySpan<byte> data, float[] pcm, int channels)
        {
            double energy = 0, noise = 0;
            for (int b = 0; b * 256 < data.Length; b++)
            {
                var block = data.Slice(b * 256, 256);
                int y = (short)(block[0] | (block[1] << 8)), index = block[2];
                int start = (b / channels) * 505 * channels + b % channels;
                for (int n = 0; n < 505 && start + n * channels < pcm.Length; n++)
                {
                    if (n > 0)
                    {
                        int code = (block[4 + (n - 1) / 2] >> (4 * ((n - 1) % 2))) & 15;
                        int s = Step[index];
                        int delta = s / 8 + (code & 1) * (s / 4) + ((code >> 1) & 1) * (s / 2) + ((code >> 2) & 1) * s;
                        y = Math.Clamp(y + (code < 8 ? delta : -delta), -32768, 32767);
                        index = Math.Clamp(index + Index[code & 7], 0, 88);
                    }
                    double x = pcm[start + n * channels], diff = x - y / 32768.0;
                    energy += x * x;
                    noise += diff * diff;
                }
            }
            return noise == 0 ? double.PositiveInfinity : 10 * Math.Log10(energy / noise);
        }
    }
}
