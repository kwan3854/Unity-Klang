#nullable enable
using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Klang.Authoring;
using UnityEditor.PackageManager;
using UnityEngine;

namespace Klang.Editor.Baking
{
    internal static class KlangMediaBaker
    {
        internal static KlangClipStorage Choose(double seconds, KlangClipStorage requested, bool highQuality = false)
        {
            if (highQuality) return KlangClipStorage.PcmInRam;
            if (requested != KlangClipStorage.Auto) return requested;
            return seconds <= 0.5 ? KlangClipStorage.PcmInRam : seconds <= 10 ? KlangClipStorage.AdpcmInRam : KlangClipStorage.VorbisStream;
        }

        internal static KlangError Bake(KlangBankSO bank, KlangCompiledBank compiled, string folder, KlangReport report)
        {
            report.Begin(bank);
            string output = Path.Combine(folder, KlangBankBaker.FileName(bank.Id) + KlangBankFiles.MediaExtension);
            string scratch = Path.Combine("Library", "Klang", "Encode", Guid.NewGuid().ToString("N"));
            try
            {
                if (compiled.Clips.Length == 0)
                {
                    if (File.Exists(output)) File.Delete(output);
                    return KlangError.None;
                }
                Directory.CreateDirectory(scratch);
                Directory.CreateDirectory(folder);
                var rows = new KlangMediaRow[compiled.Clips.Length];
                var media = new KlangCompiledMedia[rows.Length];
                string temporary = Path.Combine(scratch, "bank.tmp");
                using (var stream = File.Create(temporary))
                {
                    stream.Position = KlangMediaSource.Header + rows.Length * KlangMediaSource.Stride;
                    bool streaming = false;
                    bool highQuality = KlangSettings.Load()?.engine.highQualityResampling ?? false;
                    for (int i = 0; i < rows.Length; i++)
                    {
                        AudioClip? clip = compiled.Clips[i];
                        if (clip == null) throw new InvalidDataException("Missing clip " + i);
                        KlangMediaRule? rule = null;
                        foreach (var item in bank.media)
                        {
                            if (item == null || item.clip != clip) continue;
                            if (rule != null) throw new InvalidDataException("Duplicate media rule for " + clip.name);
                            rule = item;
                        }
                        rows[i] = WriteClip(clip, i, stream, scratch, rule, highQuality, report, out media[i]);
                        streaming |= media[i].Storage >= KlangClipStorage.VorbisStream;
                    }
                    if (streaming)
                        foreach (var e in compiled.Events)
                            if (e.PitchSemitonesMax > 12f) report.Warn(KlangIssueCode.OutOfRange, "pitchSemitones", "Pitch above 2× can underrun a stream in event " + e.Id);
                    stream.Position = 0;
                    using var writer = new BinaryWriter(stream, Encoding.UTF8, true);
                    writer.Write(KlangMediaSource.Magic);
                    writer.Write(1);
                    writer.Write(rows.Length);
                    writer.Write(KlangMediaSource.Stride);
                    writer.Write(bank.Id.Value);
                    writer.Write(stream.Length);
                    stream.Write(MemoryMarshal.AsBytes(rows.AsSpan()));
                }
                if (!EqualFiles(output, temporary))
                {
                    if (File.Exists(output)) File.Replace(temporary, output, null);
                    else File.Move(temporary, output);
                }
                compiled._media = media;
                return KlangError.None;
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException || e is InvalidDataException ||
                e is System.ComponentModel.Win32Exception || e is ArgumentException || e is OverflowException)
            {
                report.Error(KlangIssueCode.FileAccess, "media", e.Message);
                return KlangError.AssetNotBaked;
            }
            finally { if (Directory.Exists(scratch)) Directory.Delete(scratch, true); }
        }

        private static bool EqualFiles(string path, string other)
        {
            if (!File.Exists(path)) return false;
            using var a = File.OpenRead(path);
            using var b = File.OpenRead(other);
            if (a.Length != b.Length) return false;
            var first = new byte[65536];
            var second = new byte[first.Length];
            int n;
            while ((n = a.Read(first, 0, first.Length)) > 0)
                if (!KlangMediaSource.ReadAll(b, second, n) || !first.AsSpan(0, n).SequenceEqual(second.AsSpan(0, n))) return false;
            return true;
        }

        private static KlangMediaRow WriteClip(AudioClip clip, int index, Stream stream, string scratch, KlangMediaRule? rule,
            bool highQuality, KlangReport report, out KlangCompiledMedia media)
        {
            int channels = clip.channels, frames = clip.samples, rate = clip.frequency;
            if (channels < 1 || channels > 2 || frames <= 0 || rate < 8000 || rate > 192000 || clip.loadType == AudioClipLoadType.Streaming)
                throw new InvalidDataException(clip.name + " needs readable mono or stereo PCM, 8000–192000 Hz");
            var pcm = new float[checked(frames * channels)];
            if (!clip.GetData(pcm.AsSpan(), 0)) throw new InvalidDataException("Cannot read " + clip.name + ". Use Decompress On Load.");
            KlangClipStorage request = rule?.storage ?? KlangClipStorage.Auto;
            bool mips = rule?.pitchMips ?? false;
            var storage = Choose(frames / (double)rate, request, highQuality || mips);
            int kbps = rule?.kilobitsPerSecond ?? 128;
            if (storage > KlangClipStorage.OpusStream || kbps < 32 || kbps > 320) throw new InvalidDataException("Invalid media rule for " + clip.name);
            if (storage == KlangClipStorage.OpusStream && rate != 48000)
                throw new InvalidDataException(clip.name + " needs a 48000 Hz import for Opus");
            double energy = 0;
            foreach (float sample in pcm)
            {
                if (!float.IsFinite(sample)) throw new InvalidDataException("Non-finite sample in " + clip.name);
                energy += (double)sample * sample;
            }
            ulong offset = (ulong)((stream.Position + 15) & ~15L);
            stream.Position = (long)offset;
            string output = Path.Combine(scratch, "out.bin");
            if (storage != KlangClipStorage.PcmInRam)
            {
                string wav = Path.Combine(scratch, "in.wav");
                using (var writer = new BinaryWriter(File.Create(wav)))
                {
                    writer.Write(0x46464952); writer.Write(36 + pcm.Length * 4);
                    writer.Write(0x45564157); writer.Write(0x20746d66); writer.Write(16);
                    writer.Write((short)3); writer.Write((short)channels);
                    writer.Write(rate); writer.Write(rate * channels * 4);
                    writer.Write((short)(channels * 4)); writer.Write((short)32);
                    writer.Write(0x61746164); writer.Write(pcm.Length * 4);
                    writer.BaseStream.Write(MemoryMarshal.AsBytes(pcm.AsSpan()));
                }
                string result = Encode(wav, output, storage, kbps, index);
                if (storage == KlangClipStorage.AdpcmInRam && request == KlangClipStorage.Auto)
                {
                    if (!double.TryParse(result, NumberStyles.Float, CultureInfo.InvariantCulture, out double snr) || !double.IsFinite(snr))
                        throw new InvalidDataException("Invalid ADPCM SNR");
                    if (snr < 25)
                    {
                        storage = KlangClipStorage.PcmInRam;
                        report.Warn(KlangIssueCode.OutOfRange, "media", clip.name + " stored as PCM because ADPCM SNR was " + result + " dB");
                    }
                }
            }
            if (storage == KlangClipStorage.PcmInRam) stream.Write(MemoryMarshal.AsBytes(pcm.AsSpan()));
            else { using var data = File.OpenRead(output); data.CopyTo(stream); }
            media = new KlangCompiledMedia { Clip = index, Storage = storage, KilobitsPerSecond = storage >= KlangClipStorage.VorbisStream ? kbps : 0 };
            return new KlangMediaRow
            {
                Clip = index, Storage = (int)storage, Channels = channels, Rate = rate, Frames = (ulong)frames, LoopEnd = (ulong)frames,
                Flags = mips ? Klang.Native.KlangAbi.KLANG_CLIP_FLAG_PITCH_MIPS : 0,
                Offset = offset, Bytes = (ulong)stream.Position - offset, RmsDb = (float)(10 * Math.Log10(Math.Max(1e-15, energy / pcm.Length)))
            };
        }

        private static string Encode(string wav, string output, KlangClipStorage storage, int kbps, int index)
        {
            string platform = Application.platform == RuntimePlatform.OSXEditor ? "macOS" : Application.platform == RuntimePlatform.WindowsEditor ? "Windows" : "Linux";
            string tool = Path.Combine(PackageInfo.FindForAssembly(typeof(KlangMediaBaker).Assembly).resolvedPath,
                "Editor", "Tools~", platform, platform == "Windows" ? "klang-bake.exe" : "klang-bake");
            if (!File.Exists(tool)) throw new FileNotFoundException("Build klang-bake with scripts/build-native.sh --tools before encoding media");
            string format = storage == KlangClipStorage.AdpcmInRam ? "adpcm" : storage == KlangClipStorage.VorbisStream ? "vorbis" : "opus";
            var info = new ProcessStartInfo(tool, $"encode \"{wav}\" \"{output}\" {format} {kbps} {index + 1}")
            {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true
            };
            using var process = Process.Start(info);
            string result = process.StandardOutput.ReadToEnd().Trim(), error = process.StandardError.ReadToEnd();
            process.WaitForExit();
            if (process.ExitCode != 0) throw new InvalidDataException(error);
            return result;
        }
    }
}
