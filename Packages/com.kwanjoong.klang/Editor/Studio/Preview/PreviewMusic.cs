#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>Music clock maths, shared by the preview player and the Music tab. BPM counts quarter notes, as in klang.h.</summary>
    internal static class MusicMath
    {
        public static double BeatSamples(float bpm, int beatUnit, double sampleRate) => sampleRate * 60.0 / Math.Max(1f, bpm) * 4.0 / Math.Max(1, beatUnit);
        public static double BeatSamples(KlangMusicTrackSO track, double sampleRate) => BeatSamples(track.bpm, track.beatUnit, sampleRate);
        public static double BarSamples(KlangMusicTrackSO track, double sampleRate) => BeatSamples(track, sampleRate) * Math.Max(1, track.beatsPerBar);
        public static double SegmentSeconds(KlangMusicTrackSO track, KlangMusicTrackSO.Segment segment) => BarSamples(track, 1.0) * Math.Max(1, segment.bars);

        /// <summary>Clip length minus the length of the bars, in samples of the clip. 0 loops without a click.</summary>
        public static long LengthError(KlangMusicTrackSO track, KlangMusicTrackSO.Segment segment, AudioClip clip)
            => clip.samples - (long)Math.Round(SegmentSeconds(track, segment) * clip.frequency);

        /// <summary>First beat or bar line at or after a position, in samples.</summary>
        public static double NextLine(double position, double grid) => Math.Ceiling(position / grid - 1e-9) * grid;

        /// <summary>The most specific rule for a change of segment: from and to, then from, then to, then any.</summary>
        public static KlangMusicTrackSO.Transition? FindRule(KlangMusicTrackSO track, string from, string to)
        {
            KlangMusicTrackSO.Transition? best = null;
            int score = -1;
            foreach (KlangMusicTrackSO.Transition rule in track.transitions)
            {
                bool anyFrom = string.IsNullOrEmpty(rule.from), anyTo = string.IsNullOrEmpty(rule.to);
                if (!anyFrom && rule.from != from || !anyTo && rule.to != to) continue;
                int s = (anyFrom ? 0 : 2) + (anyTo ? 0 : 1);
                if (s > score) { score = s; best = rule; }
            }
            return best;
        }
    }

    /// <summary>Sample-accurate segment player of the preview: looping stems, quantized transitions, stingers, metronome.</summary>
    internal sealed class PreviewMusic
    {
        private sealed class Deck
        {
            public KlangMusicTrackSO.Segment Segment = null!;
            public double Position, Length;
            public float Gain = 1f, Step;
        }

        private struct Pending { public KlangMusicTrackSO.Segment? Segment, Then; public long At; public float Fade; public bool KeepPosition, Stop; }
        private struct Cue { public PreviewClip Clip; public long At; public float DuckDb; public int Cursor; }
        private struct StemState { public float Gain, Target, Step; }

        private readonly int _rate;
        private readonly Dictionary<ulong, KlangMusicTrackSO> _tracks = new Dictionary<ulong, KlangMusicTrackSO>();
        private readonly Dictionary<ulong, StemState> _stems = new Dictionary<ulong, StemState>();
        private readonly List<Deck> _decks = new List<Deck>();
        private readonly List<Cue> _cues = new List<Cue>();
        private KlangMusicTrackSO? _track;
        private Pending? _pending;
        private float _duck = 1f, _clickPhase;
        private int _clickLeft;
        private bool _clickAccent;

        public PreviewMusic(int sampleRate) => _rate = sampleRate;

        public long Clock { get; private set; }
        public bool Metronome { get; set; }
        public bool IsPlaying => _decks.Count > 0;
        public KlangMusicTrackSO? Track => IsPlaying ? _track : null;
        /// <summary>Where the music is going. On the way through a bridge segment this is the segment behind it.</summary>
        public string PendingSegment => _pending is { } p ? (p.Then ?? p.Segment)?.name ?? "" : "";
        /// <summary>Beats until the queued change happens, or 0.</summary>
        public float PendingBeats => _pending is { } p && _track != null ? (float)(Math.Max(0, p.At - Clock) / MusicMath.BeatSamples(_track, _rate)) : 0f;

        public void Register(KlangMusicTrackSO track) { if (track.Id.IsValid) _tracks[track.Id.Value] = track; }

        public KlangResult<KlangHandle> Play(KlangId track, KlangQuantize at, ushort token)
        {
            if (!_tracks.TryGetValue(track.Value, out KlangMusicTrackSO? asset) || asset == null) return KlangError.UnknownEvent;
            if (asset.segments.Count == 0) return KlangError.AssetNotBaked;
            if (!IsPlaying || at == KlangQuantize.Immediate) { _decks.Clear(); _pending = null; _track = asset; Enter(asset.segments[0], 0f, 0.0); }
            else { _pending = new Pending { Segment = asset.segments[0], At = Line(at), Fade = 0.02f }; _track = asset; }
            return KlangHandle.Create(KlangHandle.MaxIndex, 1, token);
        }

        public KlangResult TransitionTo(KlangId segment, KlangQuantize at)
        {
            if (_track == null || !IsPlaying) return KlangError.InvalidState;
            KlangMusicTrackSO.Segment? target = _track.segments.Find(s => KlangId.From(s.name) == segment);
            if (target == null) return KlangError.UnknownEvent;
            KlangMusicTrackSO.Transition? rule = MusicMath.FindRule(_track, Current.Segment.name, target.name);
            KlangMusicTrackSO.Segment? bridge = string.IsNullOrEmpty(rule?.via) ? null : _track.segments.Find(s => s.name == rule!.Value.via);
            bool direct = bridge == null || bridge == target || bridge == Current.Segment;
            _pending = new Pending { Segment = direct ? target : bridge, Then = direct ? null : target, At = Line(at), Fade = rule?.fadeSeconds ?? 0f, KeepPosition = direct && (rule?.keepPosition ?? false) };
            return KlangResult.Ok;
        }

        /// <summary>Drops a queued transition. The frozen interface has no call for this; Studio falls back to re-queueing the current segment.</summary>
        public void Cancel() => _pending = null;

        public KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds)
        {
            if (!stem.IsValid) return KlangError.InvalidId;
            float target = PreviewMath.ToLinear(decibels);
            StemState state = _stems.TryGetValue(stem.Value, out StemState old) ? old : new StemState { Gain = 1f };
            state.Target = target;
            state.Step = fadeSeconds > 0f ? Mathf.Abs(target - state.Gain) / (fadeSeconds * _rate) : 1f;
            _stems[stem.Value] = state;
            return KlangResult.Ok;
        }

        public KlangResult PlayStinger(KlangId stinger, KlangQuantize at)
        {
            foreach (KlangMusicTrackSO track in _tracks.Values)
            {
                if (track == null) continue;
                foreach (KlangMusicTrackSO.Stinger s in track.stingers)
                {
                    if (KlangId.From(s.name) != stinger) continue;
                    if (s.clip == null) return KlangError.AssetNotBaked;
                    _cues.Add(new Cue { Clip = PreviewClip.Of(s.clip), At = IsPlaying ? Line(at) : Clock, DuckDb = s.duckDb });
                    return KlangResult.Ok;
                }
            }
            return KlangError.UnknownEvent;
        }

        public KlangResult Stop(float fadeSeconds = 0.05f, KlangQuantize at = KlangQuantize.Immediate)
        {
            if (!IsPlaying) { _cues.Clear(); return KlangResult.Ok; }
            _pending = new Pending { Stop = true, At = Line(at), Fade = Mathf.Max(0.005f, fadeSeconds) };
            return KlangResult.Ok;
        }

        public bool TryReadPosition(out KlangMusicPosition position)
        {
            position = default;
            if (_track == null || !IsPlaying) return false;
            double beat = MusicMath.BeatSamples(_track, _rate), beats = Current.Position / beat;
            int index = (int)Math.Floor(beats + 1e-9), perBar = Math.Max(1, _track.beatsPerBar);
            position = new KlangMusicPosition
            {
                Segment = KlangId.From(Current.Segment.name), Bar = index / perBar, Beat = index % perBar, BeatPhase = Mathf.Clamp01((float)(beats - index)), Bpm = _track.bpm,
                NextBeatSample = Line(KlangQuantize.NextBeat), NextBarSample = Line(KlangQuantize.NextBar),
            };
            return true;
        }

        private Deck Current => _decks[_decks.Count - 1];

        private long Line(KlangQuantize at)
        {
            if (at == KlangQuantize.Immediate || _track == null || !IsPlaying) return Clock;
            double bar = MusicMath.BarSamples(_track, _rate), position = Current.Position, line;
            if (at == KlangQuantize.NextBeat) line = MusicMath.NextLine(position, MusicMath.BeatSamples(_track, _rate));
            else if (at == KlangQuantize.NextMarker && Current.Segment.exitBars.Count > 0)
            {
                line = double.MaxValue;
                foreach (int exit in Current.Segment.exitBars)
                {
                    double candidate = exit * bar;
                    if (candidate < position) candidate += Current.Length;
                    line = Math.Min(line, candidate);
                }
            }
            else line = MusicMath.NextLine(position, bar);
            return Clock + (long)Math.Round(line - position);
        }

        private void Enter(KlangMusicTrackSO.Segment segment, float fadeSeconds, double position)
        {
            foreach (Deck deck in _decks) deck.Step = -1f / Mathf.Max(64f, fadeSeconds * _rate);
            double length = MusicMath.BarSamples(_track!, _rate) * Math.Max(1, segment.bars);
            _decks.Add(new Deck { Segment = segment, Length = length, Position = position % length, Gain = fadeSeconds > 0f ? 0f : 1f, Step = fadeSeconds > 0f ? 1f / (fadeSeconds * _rate) : 0f });
        }

        /// <summary>Adds the music to a stereo buffer and returns whether anything is still playing.</summary>
        public bool Render(float[] stereo, int frames)
        {
            for (int i = 0; i < frames; i++, Clock++)
            {
                if (_pending is { } pending && Clock >= pending.At) { _pending = null; Apply(pending); }
                float sample = 0f;
                for (int d = _decks.Count - 1; d >= 0; d--)
                {
                    Deck deck = _decks[d];
                    sample += Stems(deck) * deck.Gain;
                    if (d == _decks.Count - 1) sample += Click(deck);
                    deck.Gain = Mathf.Clamp01(deck.Gain + deck.Step);
                    deck.Position += 1.0;
                    if (deck.Step < 0f && deck.Gain <= 0f) { _decks.RemoveAt(d); continue; }
                    if (deck.Position < deck.Length) continue;
                    bool leaving = _pending is { } next && next.Segment != null && next.At <= Clock + 1;
                    if (deck.Segment.loop || leaving || d != _decks.Count - 1) deck.Position -= deck.Length; else Advance(deck);
                }
                sample = sample * _duck + Stingers();
                stereo[i * 2] += sample; stereo[i * 2 + 1] += sample;
            }
            return IsPlaying || _cues.Count > 0;
        }

        private void Apply(in Pending pending)
        {
            if (pending.Stop) { foreach (Deck deck in _decks) deck.Step = -1f / Mathf.Max(64f, pending.Fade * _rate); return; }
            if (pending.Segment == null) return;
            Enter(pending.Segment, pending.Fade, pending.KeepPosition && IsPlaying ? Current.Position : 0.0);
            if (pending.Then != null) _pending = new Pending { Segment = pending.Then, At = Clock + (long)Math.Round(Current.Length), Fade = pending.Fade };
        }

        /// <summary>A segment that does not loop hands over to the next one in the list, or ends the track.</summary>
        private void Advance(Deck finished)
        {
            int index = _track!.segments.IndexOf(finished.Segment);
            _decks.Remove(finished);
            if (index >= 0 && index + 1 < _track.segments.Count) Enter(_track.segments[index + 1], 0f, 0.0);
        }

        private float Stems(Deck deck)
        {
            float sum = 0f;
            for (int s = 0; s < Math.Min(deck.Segment.clips.Count, _track!.stems.Count); s++)
            {
                AudioClip? asset = deck.Segment.clips[s];
                ulong id = KlangId.From(_track.stems[s].name).Value;
                float gain = 1f;
                if (_stems.TryGetValue(id, out StemState state))
                {
                    if (state.Gain != state.Target) { state.Gain = Mathf.MoveTowards(state.Gain, state.Target, state.Step); _stems[id] = state; }
                    gain = state.Gain;
                }
                if (asset == null) continue;
                PreviewClip clip = Decoded(asset);
                double at = deck.Position * clip.SampleRate / _rate;
                int i = (int)at;
                if (i + 1 >= clip.Mono.Length) continue;
                float t = (float)(at - i);
                sum += (clip.Mono[i] + (clip.Mono[i + 1] - clip.Mono[i]) * t) * gain;
            }
            return sum;
        }

        // One lookup per sample would be too slow through the shared cache, so the last clips are kept here.
        private readonly Dictionary<AudioClip, PreviewClip> _decoded = new Dictionary<AudioClip, PreviewClip>();
        private PreviewClip Decoded(AudioClip clip) => _decoded.TryGetValue(clip, out PreviewClip? found) ? found : _decoded[clip] = PreviewClip.Of(clip);

        private float Click(Deck deck)
        {
            if (!Metronome) return 0f;
            double beat = MusicMath.BeatSamples(_track!, _rate), index = Math.Floor(deck.Position / beat);
            if (deck.Position - index * beat < 1.0) { _clickLeft = _rate / 40; _clickPhase = 0f; _clickAccent = (long)index % Math.Max(1, _track!.beatsPerBar) == 0; }
            if (_clickLeft <= 0) return 0f;
            _clickPhase += (_clickAccent ? 1760f : 1175f) / _rate;
            return Mathf.Sin(2f * Mathf.PI * _clickPhase) * 0.2f * (_clickLeft-- / (_rate / 40f));
        }

        private float Stingers()
        {
            float sum = 0f, duck = 1f;
            for (int c = _cues.Count - 1; c >= 0; c--)
            {
                Cue cue = _cues[c];
                if (Clock < cue.At) continue;
                double at = cue.Cursor * (double)cue.Clip.SampleRate / _rate;
                if (at >= cue.Clip.Mono.Length) { _cues.RemoveAt(c); continue; }
                sum += cue.Clip.Mono[(int)at];
                duck = Mathf.Min(duck, PreviewMath.ToLinear(Mathf.Min(0f, cue.DuckDb)));
                cue.Cursor++;
                _cues[c] = cue;
            }
            _duck += (duck - _duck) * 0.0006f;
            return sum;
        }
    }
}
