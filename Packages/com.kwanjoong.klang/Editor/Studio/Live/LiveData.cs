#nullable enable
using System;
using System.Collections.Generic;
using Klang.LiveLink;
using Klang.Native;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>An engine that reports stage times, voice records and events: in this Editor or in a connected game.</summary>
    internal interface ILiveSource
    {
        LiveData Data { get; }
        /// <summary>Voices, stage times and paths cost the engine a little, so they run only while somebody looks.</summary>
        void Watch(bool on);
        /// <summary>The voice whose paths are wanted; 0 for none.</summary>
        void Select(ulong voice);
        /// <summary>Once per Editor update.</summary>
        void Pump(double now);
    }

    /// <summary>One line of the voice log. The same thing happening again soon after only counts up.</summary>
    internal sealed class LiveLogLine
    {
        public double Time;
        public KlangId Event;
        public string Text = "";
        public long Count = 1;
        public bool IsRefusal;
    }

    /// <summary>What an <see cref="ILiveSource"/> has reported. Texts and numbers from a network are made harmless on the way in.</summary>
    internal sealed unsafe class LiveData
    {
        public const int MaxVoices = 512, MaxLog = 200, Stages = 8;
        private const double MergeSeconds = 1.0;
        /// <summary>The engine gives no voice below this level a place among the real ones.</summary>
        private const float AudibleDb = -70f;

        public NativeTelemetrySnapshot Telemetry;
        public NativeEngineStats Stats;
        public readonly NativeVoiceRecord[] Voices = new NativeVoiceRecord[MaxVoices];
        public readonly List<KlangLinkPath> Paths = new List<KlangLinkPath>();
        public readonly List<NativePortalDesc> Portals = new List<NativePortalDesc>();
        /// <summary>Oldest first.</summary>
        public readonly List<LiveLogLine> Log = new List<LiveLogLine>();
        private bool _counted;

        public bool HasStats { get; private set; }
        /// <summary>Counts the statistics that came in, so a graph adds each of them once.</summary>
        public int StatsRevision { get; private set; }
        public int LogRevision { get; private set; }
        public int VoiceCount { get; private set; }
        public ulong Selected { get; set; }

        public float Stage(int index) => Stats.stage_us[index];

        public void Clear()
        {
            Telemetry = default; Stats = default; HasStats = _counted = false; VoiceCount = 0; Selected = 0;
            Paths.Clear(); Portals.Clear(); Log.Clear();
            LogRevision++; StatsRevision++;
        }

        public void ClearLog() { Log.Clear(); LogRevision++; }

        public void SetStats(in NativeTelemetrySnapshot telemetry, in NativeEngineStats stats, double now)
        {
            // Refused starts have no voice and so no event: the counters are all that says so.
            if (_counted)
            {
                Refused(stats.instances_culled, Stats.instances_culled, "Not started: too quiet or too far away", now);
                Refused(stats.instances_cooldown, Stats.instances_cooldown, "Not started: still in its cooldown", now);
                Refused(stats.instances_rejected, Stats.instances_rejected, "Not started: its limit, group or the engine is full", now);
            }

            Telemetry = telemetry; Stats = stats; _counted = HasStats = true;
            for (int i = 0; i < Stages; i++) if (!(Stats.stage_us[i] >= 0f && Stats.stage_us[i] < 1e6f)) Stats.stage_us[i] = 0f;
            StatsRevision++;
        }

        private void Refused(ulong now, ulong before, string text, double time)
        {
            if (now > before) Add(default, text, (long)Math.Min(now - before, 1000000UL), true, time);
        }

        /// <summary>Why a voice ended or went silent, when that was not the plan. Everything else is no news.</summary>
        public void AddEvent(in NativeEvent e, KlangId id, double now)
        {
            if (e.kind == KlangAbi.KLANG_EVENT_VOICE_VIRTUALIZED) { Add(id, WhyVirtual(e.voice), 1, false, now); return; }
            if (e.kind != KlangAbi.KLANG_EVENT_VOICE_ENDED && e.kind != KlangAbi.KLANG_EVENT_INSTANCE_ENDED) return;
            string? text = e.detail switch
            {
                KlangAbi.KLANG_END_STOLEN => "Stolen: a more important voice needed its place",
                KlangAbi.KLANG_END_REPLACED => "Replaced: its event reached its limit",
                KlangAbi.KLANG_END_INAUDIBLE => "Ended: too quiet to be heard, and not virtual",
                KlangAbi.KLANG_END_SOURCE_DESTROYED => "Ended: its clip was unloaded",
                _ => null,
            };
            if (text != null) Add(id, text, 1, false, now);
        }

        /// <summary>The event has no reason, but the record of the voice shows its level. A record from before the event proves nothing.</summary>
        private string WhyVirtual(ulong voice)
        {
            for (int i = 0; i < VoiceCount; i++)
                if (Voices[i].voice == voice && Voices[i].state == KlangAbi.KLANG_VOICE_STATE_VIRTUAL)
                    return Voices[i].audibility_db + Voices[i].hdr_gain_db < AudibleDb ? "Silent for now: too quiet to be heard" : "Silent for now: more important voices took its place";
            return "Silent for now: too quiet, or more important voices took its place";
        }

        private void Add(KlangId id, string text, long count, bool refusal, double now)
        {
            LogRevision++;
            for (int i = Log.Count - 1; i >= 0 && now - Log[i].Time < MergeSeconds; i--)
            {
                if (Log[i].Event != id || !ReferenceEquals(Log[i].Text, text)) continue;
                Log[i].Count += count;
                return;
            }

            if (Log.Count == MaxLog) Log.RemoveAt(0);
            Log.Add(new LiveLogLine { Time = now, Event = id, Text = text, Count = count, IsRefusal = refusal });
        }

        public void SetVoices(ReadOnlySpan<NativeVoiceRecord> records)
        {
            VoiceCount = Math.Min(records.Length, MaxVoices);
            for (int i = 0; i < VoiceCount; i++)
            {
                NativeVoiceRecord record = records[i];
                if (!float.IsFinite(record.position[0]) || !float.IsFinite(record.position[1]) || !float.IsFinite(record.position[2])) record.position[0] = record.position[1] = record.position[2] = 0f;
                if (!float.IsFinite(record.audibility_db)) record.audibility_db = -144f;
                if (!float.IsFinite(record.hdr_gain_db)) record.hdr_gain_db = 0f;
                if (!float.IsFinite(record.score)) record.score = 0f;
                if (!float.IsFinite(record.distance_m)) record.distance_m = 0f;
                Voices[i] = record;
            }
        }

        public void SetPaths(ReadOnlySpan<KlangLinkPath> paths)
        {
            Paths.Clear();
            foreach (KlangLinkPath item in paths)
            {
                bool usable = item.Path.portal_count <= 4 && float.IsFinite(item.Path.length_m);
                for (int i = 0; i < 12; i++) usable &= float.IsFinite(item.Path.points[i]);
                for (int i = 0; i < 3; i++) usable &= float.IsFinite(item.Path.apparent_position[i]) && float.IsFinite(item.Path.loss_db[i]);
                if (usable) Paths.Add(item);
            }
        }

        public void SetPortals(ReadOnlySpan<NativePortalDesc> portals)
        {
            Portals.Clear();
            foreach (NativePortalDesc item in portals)
            {
                bool usable = item.half_width_m > 0f && item.half_width_m < 1e4f && item.half_height_m > 0f && item.half_height_m < 1e4f && item.openness >= 0f && item.openness <= 1f;
                for (int i = 0; i < 3; i++) usable &= float.IsFinite(item.center[i]) && float.IsFinite(item.right[i]) && float.IsFinite(item.up[i]);
                if (usable) Portals.Add(item);
            }
        }

        /// <summary>The record behind a row of the voice table: the loudest voice of an instance.</summary>
        public bool TryFind(KlangHandle handle, out NativeVoiceRecord record)
        {
            for (int i = 0; i < VoiceCount; i++) if (HandleOf(Voices[i]) == handle) { record = Voices[i]; return true; }
            record = default;
            return false;
        }

        private static KlangHandle HandleOf(in NativeVoiceRecord v) => new KlangHandle(v.user_data != 0UL ? v.user_data : v.voice);

        public static KlangVoiceInfo ToInfo(in NativeVoiceRecord v) => new KlangVoiceInfo
        {
            Handle = HandleOf(v), Event = new KlangId(v.source), Position = new Vector3(v.position[0], v.position[1], v.position[2]),
            Audibility = v.audibility_db <= -144f ? 0f : KlangMath.DbToGain(Mathf.Min(v.audibility_db, 24f)), Bus = (KlangBusKind)Math.Min(v.bus, 31u),
            IsVirtual = (byte)(v.state == KlangAbi.KLANG_VOICE_STATE_REAL ? 0 : 1),
        };

        public static string SpatialName(uint spatial) => spatial switch
        {
            KlangAbi.KLANG_SPATIAL_2D => "2D", KlangAbi.KLANG_SPATIAL_STEREO_PAN => "pan", KlangAbi.KLANG_SPATIAL_HRTF => "HRTF",
            KlangAbi.KLANG_SPATIAL_SOUNDFIELD => "soundfield", KlangAbi.KLANG_SPATIAL_HRTF_DIRECT => "HRTF direct", _ => "mode " + spatial,
        };
    }

    /// <summary>The engine of this Editor, in Play Mode or as the preview.</summary>
    internal sealed unsafe class LocalLive : ILiveSource, IKlangLiveTap
    {
        private readonly KlangEngine _engine;
        private readonly NativePathInfo[] _paths = new NativePathInfo[KlangAbi.KLANG_MAX_VOICE_PATHS];
        private readonly KlangLinkPath[] _found = new KlangLinkPath[KlangAbi.KLANG_MAX_VOICE_PATHS];
        private NativeVoiceRecord[]? _voices;
        private NativePortalDesc[]? _portals;
        private bool _on;
        private double _now, _nextPaths;

        public LocalLive(KlangEngine engine) => _engine = engine;
        public LiveData Data { get; } = new LiveData();

        public void Watch(bool on)
        {
            _on = on;
            _engine.WatchLive(KlangEngine.LiveWatcher.Studio, on ? KlangAbi.KLANG_LIVE_FLAG_VOICES | KlangAbi.KLANG_LIVE_FLAG_STAGES | KlangAbi.KLANG_LIVE_FLAG_PATHS : 0u);
            // Only one can listen. A link that is being tested in this Editor was here first.
            if (on) _engine.LiveTap ??= this;
            else if (ReferenceEquals(_engine.LiveTap, this)) _engine.LiveTap = null;
        }

        public void Select(ulong voice) => Data.Selected = voice;

        public void Pump(double now)
        {
            _now = now;
            if (!_on || !_engine.TryReadLive(out NativeTelemetrySnapshot telemetry, out NativeEngineStats stats)) return;
            Data.SetStats(telemetry, stats, now);
            _voices ??= new NativeVoiceRecord[LiveData.MaxVoices];
            int count;
            fixed (NativeVoiceRecord* voices = _voices) count = _engine.ReadLiveVoices(voices, _voices.Length);
            Data.SetVoices(_voices.AsSpan(0, count));
            if (now < _nextPaths) return;
            _nextPaths = now + 0.1;
            _portals ??= new NativePortalDesc[KlangAbi.KLANG_MAX_PORTALS];
            fixed (NativePortalDesc* portals = _portals) count = _engine.ReadLivePortals(portals, _portals.Length);
            Data.SetPortals(_portals.AsSpan(0, count));
            uint found = 0;
            if (Data.Selected != 0UL)
                fixed (NativePathInfo* paths = _paths)
                    if (_engine.Api.VoicePaths(_engine.NativeHandle, Data.Selected, paths, (uint)_paths.Length, out found) != KlangAbi.KLANG_STATUS_OK) found = 0;
            for (uint i = 0; i < found && i < _found.Length; i++) _found[i] = new KlangLinkPath { Voice = Data.Selected, Path = _paths[i] };
            Data.SetPaths(_found.AsSpan(0, (int)Math.Min(found, (uint)_found.Length)));
        }

        void IKlangLiveTap.BeforeUpdate(KlangEngine engine) { }
        void IKlangLiveTap.AfterUpdate(KlangEngine engine) { }
        void IKlangLiveTap.OnEvents(KlangEngine engine, NativeEvent* events, uint count)
        {
            for (uint i = 0; i < count; i++) Data.AddEvent(events[i], engine.EventOf(events[i].user_data), _now);
        }
    }
}
