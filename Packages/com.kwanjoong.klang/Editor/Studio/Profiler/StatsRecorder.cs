#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The bug report file: one array per figure, plus the commands Studio sent. It holds engine figures and asset keys
    /// only, no user name and no paths.
    /// </summary>
    [Serializable] internal sealed class StatsRecording
    {
        public int formatVersion = 1;
        public string unity = "", platform = "", processor = "", backend = "", output = "", audioThread = "";
        public int sampleRate, blockFrames;
        public float seconds;
        public long nativeBytes, sampleBytes;
        public List<float> time = new List<float>(), blockMicros = new List<float>(), cpuLoad = new List<float>();
        public List<int> realVoices = new List<int>(), virtualVoices = new List<int>();
        public List<long> stolen = new List<long>(), rejected = new List<long>(), sanitized = new List<long>(), underruns = new List<long>();
        public float p50, p95, p99, peak;
        public List<StudioCommand> commands = new List<StudioCommand>();
    }

    internal sealed class StatsRecorder
    {
        public const float Seconds = 60f;
        private StatsRecording? _data;
        private double _start;

        public bool IsRecording => _data != null;
        public float Elapsed { get; private set; }

        public void Start(double now) { _data = new StatsRecording(); _start = now; Elapsed = 0f; }

        /// <summary>Adds one sample. True when the minute is full.</summary>
        public bool Add(in KlangEngineStats s, double now)
        {
            if (_data == null) return false;
            Elapsed = (float)(now - _start);
            _data.time.Add((float)Math.Round(Elapsed, 4)); _data.blockMicros.Add((float)Math.Round(s.BlockMicrosLast, 2)); _data.cpuLoad.Add((float)Math.Round(s.CpuLoad, 5));
            _data.realVoices.Add(s.RealVoices); _data.virtualVoices.Add(s.VirtualVoices);
            _data.stolen.Add(s.VoicesStolen); _data.rejected.Add(s.CommandsRejected); _data.sanitized.Add(s.SanitizedSamples); _data.underruns.Add(s.PcmUnderruns);
            _data.sampleRate = s.SampleRate; _data.blockFrames = s.BlockFrames; _data.nativeBytes = s.NativeBytes; _data.sampleBytes = s.SampleBytes;
            _data.output = s.Output.ToString();
            _data.audioThread = s.AudioThreadAttached == 1 ? "detached" : s.AudioThreadAttached == 2 ? "attached" : "unknown";
            return Elapsed >= Seconds;
        }

        /// <summary>Ends the recording and returns the JSON text. Command times are relative to the start.</summary>
        public string Finish(string backend, IEnumerable<StudioCommand> log)
        {
            if (!(_data is { } data)) return "";
            _data = null;
            data.unity = Application.unityVersion; data.platform = Application.platform.ToString(); data.processor = SystemInfo.processorType; data.backend = backend;
            data.seconds = Elapsed;
            var history = new StatsHistory();
            foreach (float micros in data.blockMicros) history.Add(new KlangEngineStats { BlockMicrosLast = micros });
            history.Summarize();
            data.p50 = history.P50; data.p95 = history.P95; data.p99 = history.P99; data.peak = history.Peak;
            foreach (StudioCommand command in log)
            {
                if (command.time < _start) continue;
                StudioCommand relative = command;
                relative.time = Math.Round(command.time - _start, 4);
                data.commands.Add(relative);
            }
            return JsonUtility.ToJson(data, true);
        }

        /// <summary>Writes to Logs/Klang, which Unity projects do not commit.</summary>
        public static string Save(string json, DateTime time)
        {
            string folder = Path.Combine("Logs", "Klang");
            Directory.CreateDirectory(folder);
            string path = Path.Combine(folder, "klang-" + time.ToString("yyyyMMdd-HHmmss", System.Globalization.CultureInfo.InvariantCulture) + ".json");
            File.WriteAllText(path, json);
            return path;
        }
    }
}
