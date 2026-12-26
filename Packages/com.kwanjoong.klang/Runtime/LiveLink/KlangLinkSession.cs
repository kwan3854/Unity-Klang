#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Runtime.InteropServices;
using System.Text;
using Klang.Authoring;
using Klang.Native;

namespace Klang.LiveLink
{
    /// <summary>
    /// The main thread's half of the player's end. It hangs on the engine: right before each update it carries out what
    /// the client has asked for, and right after it copies the telemetry that the client wants. All memory is allocated
    /// before the first client comes.
    /// </summary>
    internal sealed unsafe class KlangLinkSession : IKlangLiveTap, IDisposable
    {
        private const int EventCapacity = 256, NameChunk = 8192;

        private readonly KlangLinkServer _server;
        private readonly double _keepSeconds;
        private readonly KlangLinkOverrides _overrides = new KlangLinkOverrides();
        private readonly NativeVoiceRecord[] _voices = new NativeVoiceRecord[KlangAbi.KLANG_MAX_VIRTUAL_VOICES];
        private readonly NativeMeterFrame[] _meters = new NativeMeterFrame[KlangAbi.KLANG_MAX_BUSES];
        private readonly NativePortalDesc[] _portals = new NativePortalDesc[KlangAbi.KLANG_MAX_PORTALS];
        private readonly NativePathInfo[] _paths = new NativePathInfo[KlangAbi.KLANG_MAX_VOICE_PATHS];
        private readonly NativeEvent[] _events = new NativeEvent[EventCapacity];
        // As many as one inbox can ask for, so that none is ever lost.
        private readonly KlangLinkResult[] _results = new KlangLinkResult[KlangLinkServer.InboxBytes / KlangLinkHeader.Size + 1];
        private KlangLinkWriter _names = new KlangLinkWriter(0);
        private KlangEngine? _engine;
        private KlangLinkSubscribe _wanted;
        private int _epoch, _eventCount, _eventsLost, _resultCount, _dropped, _nameAt;
        private double _nextTick, _nextPaths, _leftAt = -1.0;
        private bool _ticked;

        internal KlangLinkSession(KlangLinkServer server, double keepSeconds = 5.0)
        {
            _server = server;
            _keepSeconds = keepSeconds;
        }

        internal KlangLinkOverrides Overrides => _overrides;
        internal bool IsConnected => _epoch != 0;

        /// <summary>Follows the engine of the game. It never starts one.</summary>
        internal void Attach(KlangEngine? engine, KlangBankSO? bank)
        {
            if (ReferenceEquals(engine, _engine)) return;
            Detach();
            _engine = engine;
            if (engine == null) return;
            engine.LiveTap = this;
            _overrides.Move();
            _server.EngineRate = engine.SampleRate;
            CollectNames(engine, bank);
            Watch();
        }

        private void Detach()
        {
            if (_engine == null) return;
            if (ReferenceEquals(_engine.LiveTap, this)) _engine.LiveTap = null;
            _engine.WatchLive(KlangEngine.LiveWatcher.Link, 0u);
            _engine = null;
            _eventCount = 0;
        }

        /// <summary>Gives the engine back as the game had it.</summary>
        public void Dispose()
        {
            if (_engine != null && _engine.NativeHandle != 0UL) _overrides.Revert(_engine);
            Detach();
            _server.Dispose();
        }

        /// <summary>Once per frame, after the game. Answers the client while no engine runs or the game does not update it.</summary>
        internal void EndFrame()
        {
            if (!_ticked)
            {
                Drain(null);
                Send(null);
            }

            _ticked = false;
        }

        // ---- IKlangLiveTap ----

        void IKlangLiveTap.BeforeUpdate(KlangEngine engine)
        {
            _ticked = true;
            Drain(engine);
            if (_leftAt >= 0.0 && KlangLinkClock.Seconds - _leftAt >= _keepSeconds)
            {
                _leftAt = -1.0;
                _overrides.Revert(engine);
            }

            _overrides.Keep(engine);
        }

        void IKlangLiveTap.OnEvents(KlangEngine engine, NativeEvent* events, uint count)
        {
            if ((_wanted.Topics & KlangLinkTopics.Events) == 0) return;
            for (uint i = 0; i < count; i++)
            {
                if (_eventCount == EventCapacity) { _eventsLost += (int)(count - i); return; }
                ref NativeEvent copy = ref _events[_eventCount++];
                copy = events[i];
                // Music events use the field for their segment. For a voice it is free, and says which event it belongs to.
                if (copy.kind <= KlangAbi.KLANG_EVENT_VOICE_LATE_START || copy.kind == KlangAbi.KLANG_EVENT_INSTANCE_ENDED) copy.track = engine.EventOf(copy.user_data).Value;
            }
        }

        void IKlangLiveTap.AfterUpdate(KlangEngine engine) => Send(engine);

        // ---- From the client ----

        private void Drain(KlangEngine? engine)
        {
            // The answers to the last messages wait for the network. Until they are gone the client gets no further.
            if (_resultCount > 0 && _epoch != 0 && _epoch == _server.Epoch) return;
            ReadOnlySpan<byte> inbox = _server.TakeInbox(out int epoch);
            Follow(epoch);
            while (inbox.Length >= KlangLinkHeader.Size)
            {
                var header = MemoryMarshal.Read<KlangLinkHeader>(inbox);
                ReadOnlySpan<byte> payload = inbox.Slice(KlangLinkHeader.Size, (int)header.Length);
                inbox = inbox.Slice(KlangLinkHeader.Size + payload.Length);
                int status = header.Type switch
                {
                    KlangLinkMessage.Subscribe => Subscribe(MemoryMarshal.Read<KlangLinkSubscribe>(payload)),
                    KlangLinkMessage.Names => ReadNames(payload),
                    _ => engine != null ? _overrides.Apply(engine, header.Type, payload) : KlangAbi.KLANG_STATUS_INVALID_ENGINE,
                };
                if (_epoch != 0) _results[_resultCount++] = new KlangLinkResult { Sequence = header.Sequence, Status = status };
            }
        }

        private void Follow(int epoch)
        {
            if (epoch == _epoch) return;
            _leftAt = epoch == 0 ? KlangLinkClock.Seconds : -1.0;
            _epoch = epoch;
            _wanted = default;
            _resultCount = _eventCount = _eventsLost = _dropped = _nameAt = 0;
            Watch();
        }

        private int Subscribe(in KlangLinkSubscribe wanted)
        {
            if ((wanted.Topics & ~KlangLinkTopics.All) != 0 || wanted.Rate == 0 || wanted.PathRate == 0 || wanted.SelectedCount > KlangLinkSubscribe.MaxSelected) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            bool names = (_wanted.Topics & KlangLinkTopics.Names) == 0;
            _wanted = wanted;
            if (names) _nameAt = 0;
            _nextTick = _nextPaths = 0.0;
            Watch();
            return KlangAbi.KLANG_STATUS_OK;
        }

        private void Watch()
        {
            uint flags = 0u;
            if ((_wanted.Topics & KlangLinkTopics.Voices) != 0) flags |= KlangAbi.KLANG_LIVE_FLAG_VOICES;
            if ((_wanted.Topics & KlangLinkTopics.StageTimes) != 0) flags |= KlangAbi.KLANG_LIVE_FLAG_STAGES;
            if ((_wanted.Topics & KlangLinkTopics.Paths) != 0) flags |= KlangAbi.KLANG_LIVE_FLAG_PATHS;
            _engine?.WatchLive(KlangEngine.LiveWatcher.Link, flags);
        }

        private int ReadNames(ReadOnlySpan<byte> payload)
        {
            while (payload.Length >= sizeof(KlangLinkName))
            {
                var name = MemoryMarshal.Read<KlangLinkName>(payload);
                int length = sizeof(KlangLinkName) + name.Bytes;
                if (length > payload.Length || name.Kind != KlangLinkNameKind.Parameter || !_overrides.Name(name.Index, new KlangRtpcId(name.Id))) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
                payload = payload.Slice(length);
            }

            return payload.IsEmpty ? KlangAbi.KLANG_STATUS_OK : KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
        }

        // ---- To the client ----

        private void Send(KlangEngine? engine)
        {
            if (_epoch == 0) return;
            double now = KlangLinkClock.Seconds;
            bool due = engine != null && (_wanted.Topics & ~KlangLinkTopics.StageTimes) != 0 && now >= _nextTick;
            if (!due && _resultCount == 0) return;
            if (due) _nextTick = Next(_nextTick, now, _wanted.Rate);
            KlangLinkWriter? tick = _server.BeginTick();
            if (tick == null)
            {
                // The network is behind. The game does not wait for it: this one is left out.
                if (due) _dropped++;
                return;
            }

            for (int i = 0; i < _resultCount; i++) tick.Add(KlangLinkMessage.Result, _results[i]);
            _resultCount = 0;
            if (due) WriteTelemetry(engine!, tick, now);
            _server.CommitTick(_epoch);
        }

        private static double Next(double at, double now, int rate)
        {
            double period = 1.0 / Math.Min(rate, 60);
            return now - at > period ? now + period * 0.5 : at + period;
        }

        private void WriteTelemetry(KlangEngine engine, KlangLinkWriter tick, double now)
        {
            KlangLinkTopics topics = _wanted.Topics;
            _server.EngineRate = engine.SampleRate;
            if ((topics & KlangLinkTopics.Stats) != 0 && engine.TryReadLive(out NativeTelemetrySnapshot snapshot, out NativeEngineStats stats))
            {
                tick.Begin(KlangLinkMessage.Stats, _dropped);
                tick.Write(snapshot);
                tick.Write(stats);
                if (tick.End()) _dropped = 0;
            }

            if ((topics & KlangLinkTopics.Meters) != 0)
            {
                int count;
                fixed (NativeMeterFrame* meters = _meters) count = engine.ReadLiveMeters(meters, _meters.Length);
                tick.Add(KlangLinkMessage.Meters, MemoryMarshal.AsBytes(_meters.AsSpan(0, count)));
            }

            if ((topics & KlangLinkTopics.Voices) != 0)
            {
                int count;
                fixed (NativeVoiceRecord* voices = _voices) count = engine.ReadLiveVoices(voices, Math.Min(_voices.Length, (int)Math.Min(_wanted.MaxVoices, int.MaxValue)));
                tick.Add(KlangLinkMessage.Voices, MemoryMarshal.AsBytes(_voices.AsSpan(0, count)));
            }

            if (_eventCount > 0)
            {
                tick.Begin(KlangLinkMessage.Events, _eventsLost);
                tick.Write(MemoryMarshal.AsBytes(_events.AsSpan(0, _eventCount)));
                if (tick.End()) _eventCount = _eventsLost = 0;
            }

            if (now >= _nextPaths)
            {
                _nextPaths = Next(_nextPaths, now, _wanted.PathRate);
                if ((topics & KlangLinkTopics.Paths) != 0) WritePaths(engine, tick);
                if ((topics & KlangLinkTopics.Portals) != 0) WritePortals(engine, tick);
            }

            if ((topics & KlangLinkTopics.Names) != 0) WriteNames(tick);
        }

        private void WritePaths(KlangEngine engine, KlangLinkWriter tick)
        {
            if (_wanted.SelectedCount == 0) return;
            tick.Begin(KlangLinkMessage.Paths);
            for (int i = 0; i < _wanted.SelectedCount; i++)
            {
                uint count;
                int status;
                fixed (NativePathInfo* paths = _paths) status = engine.Api.VoicePaths(engine.NativeHandle, _wanted.Selected[i], paths, (uint)_paths.Length, out count);
                if (status != KlangAbi.KLANG_STATUS_OK) continue; // it has ended, or this library has no paths
                for (uint p = 0; p < count && p < _paths.Length; p++) tick.Write(new KlangLinkPath { Voice = _wanted.Selected[i], Path = _paths[p] });
            }

            tick.End();
        }

        private void WritePortals(KlangEngine engine, KlangLinkWriter tick)
        {
            int count;
            fixed (NativePortalDesc* portals = _portals) count = engine.ReadLivePortals(portals, _portals.Length);
            if (count > 0) tick.Add(KlangLinkMessage.Portals, MemoryMarshal.AsBytes(_portals.AsSpan(0, count)));
        }

        /// <summary>Names go last, a piece per tick, so that the first ticks are not late.</summary>
        private void WriteNames(KlangLinkWriter tick)
        {
            if (_nameAt >= _names.Length) return;
            ReadOnlySpan<byte> rest = _names.Buffer.AsSpan(_nameAt, _names.Length - _nameAt);
            int length = 0;
            while (length < rest.Length)
            {
                int next = length + sizeof(KlangLinkName) + MemoryMarshal.Read<KlangLinkName>(rest.Slice(length)).Bytes;
                if (next > NameChunk) break;
                length = next;
            }

            if (tick.Add(KlangLinkMessage.Names, rest.Slice(0, length))) _nameAt += length;
        }

        private void CollectNames(KlangEngine engine, KlangBankSO? bank)
        {
            _nameAt = 0;
            int events = bank != null ? bank.events.Count : 0, snapshots = engine.LiveSnapshotCount;
            _names = new KlangLinkWriter((events + snapshots + 1) * (sizeof(KlangLinkName) + MaxNameBytes));
            _names.Write(new KlangLinkName { Id = (ulong)engine.SampleRate, Kind = KlangLinkNameKind.Engine });
            for (int i = 0; i < events; i++) if (bank!.events[i] is { } item && item != null) AddName(KlangLinkNameKind.Event, i, item.Id, item.Key);
            for (int i = 0; i < snapshots; i++)
            {
                KlangId id = engine.LiveSnapshotId(i);
                string name = "";
                for (int k = 0; bank != null && k < bank.snapshots.Count; k++) if (bank.snapshots[k] != null && bank.snapshots[k].Id == id) name = bank.snapshots[k].Key;
                AddName(KlangLinkNameKind.Snapshot, i, id, name);
            }
        }

        private const int MaxNameBytes = 192;

        private void AddName(KlangLinkNameKind kind, int index, KlangId id, string name)
        {
            byte[] text = Encoding.UTF8.GetBytes(name);
            int length = text.Length <= MaxNameBytes ? text.Length : 0; // the client knows the id at least
            _names.Write(new KlangLinkName { Id = id.Value, Kind = kind, Index = (ushort)index, Bytes = (ushort)length });
            _names.Write(text.AsSpan(0, length));
        }
    }
}
#endif
