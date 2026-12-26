#nullable enable
using System;
using System.Collections.Generic;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private const float DefaultMusicFade = 0.5f;

        private readonly Dictionary<ulong, KlangMusicData> _tracks = new Dictionary<ulong, KlangMusicData>();
        private KlangMusicData? _music;
        private KlangHandle _musicHandle;
        private int _segment = -1, _nextSegment = -1, _bridgeTarget = -1; // playing, requested, and what follows the bridge
        private int _stingers;
        private float _duckDb;
        private ulong _musicEnd; // when a segment without a successor runs out, 0 = it goes on
        private bool _stemsDirty;

        private void ResetMusic()
        {
            _music = null;
            _musicHandle = default;
            _segment = _nextSegment = _bridgeTarget = -1;
            _stingers = 0;
            _duckDb = 0f;
            _musicEnd = 0UL;
            _stemsDirty = false;
        }

        public KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate)
        {
            if (_engine == 0UL) return Refused(KlangError.EngineNotRunning, "PlayTrack");
            if (!_tracks.TryGetValue(track.Value, out KlangMusicData music)) return Refused(_tracks.Count == 0 ? KlangError.BankNotLoaded : KlangError.UnknownEvent, "PlayTrack");
            int index = Allocate(KlangInstanceKind.Track);
            if (index < 0) return Refused(KlangError.CapacityExceeded, "PlayTrack");
            KlangError error = SendTransition(music, 0, at, _music != null ? DefaultMusicFade : 0f, false);
            if (error != KlangError.None)
            {
                Release(index);
                return Refused(error, "PlayTrack");
            }

            // One piece of music at a time: the handle of the one that fades out becomes stale.
            if (Resolve(_musicHandle, out int old) == KlangError.None) Release(old);
            _music = music;
            _bridgeTarget = -1;
            _instances[index].Id = track;
            _instances[index].Bus = KlangBusKind.Music;
            _stemsDirty = true;
            Array.Fill(music.SentGain, -1f);
            return _musicHandle = HandleOf(index);
        }

        /// <summary>
        /// Goes to another segment. The most specific rule of the track decides about fade, bridge and position, and about
        /// the moment too as long as <paramref name="at"/> keeps its default.
        /// </summary>
        public KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (_music == null) return KlangError.InvalidState;
            int to = _music.FindSegment(segment);
            if (to < 0) return KlangError.InvalidId;
            KlangId from = _segment >= 0 ? _music.Segments[_segment].Id : default;
            int rule = _music.FindRule(from, segment), target = to;
            float fade = DefaultMusicFade;
            bool keep = false;
            _bridgeTarget = -1;
            if (rule >= 0)
            {
                KlangTransitionData found = _music.Transitions[rule];
                if (at == KlangQuantize.NextBar) at = found.At;
                fade = found.Fade;
                keep = found.KeepPosition;
                if (found.Via >= 0 && found.Via != to && found.Via != _segment)
                {
                    target = found.Via;
                    _bridgeTarget = to;
                }
            }

            KlangError error = SendTransition(_music, target, at, fade, keep);
            if (error != KlangError.None) _bridgeTarget = -1;
            return error == KlangError.None ? KlangResult.Ok : error;
        }

        private KlangError SendTransition(KlangMusicData music, int segment, KlangQuantize at, float fade, bool keepPosition)
        {
            if ((uint)at > (uint)KlangQuantize.NextMarker) return KlangError.InvalidArgument;
            KlangSegmentData to = music.Segments[segment];
            if (to.Track == 0UL) return to.Error;
            // Without a marker this would wait forever.
            if (at == KlangQuantize.NextMarker && (_music == null || _segment < 0 || _music.Segments[_segment].ExitBars.Length == 0)) at = KlangQuantize.NextBar;
            var transition = new NativeMusicTransition
            {
                track = to.Track, quantize = (uint)at, fade_curve = KlangAbi.KLANG_FADE_EQUAL_POWER, fade_in_ms = fade * 1000f, fade_out_ms = fade * 1000f,
                stinger_gain = 1f, sync_position = keepPosition ? 1u : 0u,
            };
            KlangResult sent = KlangResult.FromNative(_api.Transition(_engine, &transition));
            if (sent.IsError) return sent.Error;
            _nextSegment = segment;
            _musicEnd = 0UL;
            return KlangError.None;
        }

        /// <summary>The fader of a stem, in every segment of the playing track. Replaces the authored gain.</summary>
        public KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(decibels) || !float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            if (_music == null) return KlangError.InvalidState;
            int index = _music.FindStem(stem);
            if (index < 0) return KlangError.InvalidId;
            _music.StemGainDb[index] = Math.Min(decibels, 12f);
            SendStem(index, Math.Max(0f, fadeSeconds) * 1000f);
            return KlangResult.Ok;
        }

        /// <summary>A short clip on the grid, over the music, which ducks by the authored amount while it sounds.</summary>
        public KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if ((uint)at > (uint)KlangQuantize.NextMarker) return KlangError.InvalidArgument;
            KlangStingerData found = default;
            if (_music == null || !FindStinger(_music, stinger, ref found))
            {
                foreach (KlangMusicData track in _tracks.Values) if (FindStinger(track, stinger, ref found)) break;
            }

            if (!found.Id.IsValid) return KlangError.InvalidId;
            if (found.Clip < 0) return KlangError.AssetNotBaked;
            ref KlangClipStore.Entry clip = ref _clips.Entries[found.Clip];
            if (clip.Id == 0UL) return clip.Error;
            int index = Allocate(KlangInstanceKind.Stinger);
            if (index < 0) return KlangError.CapacityExceeded;
            ref KlangInstance instance = ref _instances[index];
            instance.Bus = KlangBusKind.Music;
            instance.Priority = 200;
            instance.Id = stinger;
            instance.DuckDb = found.DuckDb;
            _stingers++;
            KlangVoiceMix mix = ContactMix(ref instance);
            NativeVoiceCommand command = Command(ref instance, index, mix);
            command.source_kind = KlangAbi.KLANG_SOURCE_CLIP;
            command.source = clip.Id;
            command.quantize = (uint)at;
            KlangError error = AddContactVoice(index, _api.Play(_engine, &command, null, out ulong voice), voice, mix);
            if (error == KlangError.None) return KlangResult.Ok;
            Release(index);
            return error;
        }

        private static bool FindStinger(KlangMusicData track, KlangId id, ref KlangStingerData found)
        {
            for (int i = 0; i < track.Stingers.Length; i++)
            {
                if (track.Stingers[i].Id != id || !id.IsValid) continue;
                found = track.Stingers[i];
                return true;
            }

            return false;
        }

        public KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            if ((uint)at > (uint)KlangQuantize.NextMarker) return KlangError.InvalidArgument;
            if (_music == null) return KlangResult.Ok;
            var transition = new NativeMusicTransition { quantize = (uint)at, fade_out_ms = Math.Max(0f, fadeSeconds) * 1000f };
            KlangResult sent = KlangResult.FromNative(_api.Transition(_engine, &transition));
            if (sent.IsError) return sent;
            // The music ends for the caller now, even if it plays on to the next bar.
            EndMusic();
            return KlangResult.Ok;
        }

        private void EndMusic()
        {
            if (Resolve(_musicHandle, out int index) == KlangError.None) Release(index);
            _music = null;
            _musicHandle = default;
            _segment = _nextSegment = _bridgeTarget = -1;
            _musicEnd = 0UL;
        }

        public bool TryReadPosition(out KlangMusicPosition position)
        {
            position = default;
            NativeMusicPosition native;
            if (_engine == 0UL || _api.MusicPosition(_engine, &native) != KlangAbi.KLANG_STATUS_OK || native.running == 0) return false;
            position = new KlangMusicPosition
            {
                Segment = _music != null && _segment >= 0 ? _music.Segments[_segment].Id : default, Bar = (int)native.bar, Beat = (int)native.beat,
                BeatPhase = native.beat_phase, Bpm = (float)native.bpm, NextBeatSample = (long)native.next_beat_sample, NextBarSample = (long)native.next_bar_sample,
            };
            return true;
        }

        private void OnMusicTransition(in NativeEvent e)
        {
            if (_music == null || e.track == 0UL) return;
            int started = -1;
            for (int i = 0; i < _music.Segments.Length && started < 0; i++) if (_music.Segments[i].Track == e.track) started = i;
            if (started < 0) return; // still a segment of the previous track
            _segment = started;
            if (_nextSegment == started) _nextSegment = -1;
            KlangSegmentData segment = _music.Segments[started];
            _musicEnd = segment.Loop || _bridgeTarget >= 0 || _music.FindFollower(started) >= 0 ? 0UL : e.sample_time + (ulong)(segment.Seconds * _sampleRate);
        }

        /// <summary>In the last bar of a bridge, or of a segment that does not loop, queues what comes after it.</summary>
        private void OnMusicBar(in NativeEvent e)
        {
            if (_music == null || _segment < 0 || _nextSegment >= 0 || _music.Segments[_segment].Track != e.track) return;
            KlangSegmentData segment = _music.Segments[_segment];
            if (e.bar % (uint)segment.Bars != (uint)segment.Bars - 1u) return;
            int next = _bridgeTarget;
            _bridgeTarget = -1;
            if (next < 0 && !segment.Loop) next = _music.FindFollower(_segment);
            if (next >= 0) SendTransition(_music, next, KlangQuantize.NextBar, 0.05f, false);
        }

        private void WatchMusicEnd()
        {
            if (_musicEnd == 0UL || _clock < _musicEnd || _nextSegment >= 0) return;
            var stop = default(NativeMusicTransition);
            _api.Transition(_engine, &stop);
            EndMusic();
        }

        private void OnStingerStarted(int index)
        {
            _duckDb = Math.Min(_duckDb, _instances[index].DuckDb);
            _stemsDirty = true;
        }

        private void OnStingerEnded()
        {
            if (--_stingers > 0) return;
            _stingers = 0;
            _stemsDirty |= _duckDb != 0f;
            _duckDb = 0f;
        }

        private void FlushStems()
        {
            if (!_stemsDirty || _music == null) return;
            _stemsDirty = false;
            for (int i = 0; i < _music.StemIds.Length; i++) SendStem(i, 120f);
        }

        /// <summary>Every segment is a native track of its own, so all of them follow the fader.</summary>
        private void SendStem(int stem, float rampMs)
        {
            KlangMusicData music = _music!;
            float gain = KlangMath.DbToGain(music.StemGainDb[stem] + _duckDb);
            int parameter = music.StemParameters[stem];
            if (parameter >= 0 && _parameters.IsSet[parameter]) gain *= Mathf.Clamp01(_parameters.Values[parameter]);
            if (gain == music.SentGain[stem]) return;
            music.SentGain[stem] = gain;
            foreach (KlangSegmentData segment in music.Segments)
            {
                if (segment.Track == 0UL || segment.NativeStems[stem] < 0) continue;
                if (_api.StemGain(_engine, segment.Track, (uint)segment.NativeStems[stem], gain, rampMs, KlangAbi.KLANG_QUANTIZE_IMMEDIATE) != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) continue;
                music.SentGain[stem] = -1f;
                _stemsDirty = true;
            }
        }

        /// <summary>Creates the native tracks whose clips have arrived.</summary>
        private void UploadTracks()
        {
            _tracksWaiting = false;
            foreach (KlangMusicData music in _tracks.Values)
            {
                foreach (KlangSegmentData segment in music.Segments)
                {
                    if (segment.Track != 0UL || segment.Error != KlangError.BankNotLoaded) continue;
                    UploadSegment(music, segment);
                    _tracksWaiting |= segment.Error == KlangError.BankNotLoaded;
                }
            }
        }

        private void UploadSegment(KlangMusicData music, KlangSegmentData segment)
        {
            var desc = new NativeMusicTrackDesc
            {
                struct_size = (uint)sizeof(NativeMusicTrackDesc), bus = KlangAbi.KLANG_BUS_MUSIC, bpm = music.Bpm, beats_per_bar = (uint)music.BeatsPerBar,
                beat_unit = (uint)music.BeatUnit, subdivisions = 1, user_data = segment.Id.Value,
            };
            int rate = 0;
            long frames = 0;
            for (int i = 0; i < segment.Clips.Length; i++)
            {
                if (segment.Clips[i] < 0) continue;
                ref KlangClipStore.Entry clip = ref _clips.Entries[segment.Clips[i]];
                if (clip.Id == 0UL) { segment.Error = clip.Error; return; }
                desc.stems[(int)desc.stem_count] = clip.Id;
                desc.stem_gain[(int)desc.stem_count++] = KlangMath.DbToGain(music.StemGainDb[i]);
                rate = clip.Rate;
                frames = Math.Max(frames, clip.Frames);
            }

            if (desc.stem_count == 0) { segment.Error = KlangError.AssetNotBaked; return; }
            segment.Seconds = frames / (float)rate;
            double bar = music.SecondsPerBar * rate;
            if (segment.Loop) desc.loop_end_frame = (ulong)Math.Min(frames, Math.Round(segment.Bars * bar));
            NativeMusicMarker* markers = stackalloc NativeMusicMarker[Math.Max(1, Math.Min(segment.ExitBars.Length, 256))];
            for (; desc.marker_count < Math.Min(segment.ExitBars.Length, 256); desc.marker_count++)
            {
                int exit = segment.ExitBars[desc.marker_count];
                markers[desc.marker_count] = new NativeMusicMarker { frame = (ulong)Math.Round(exit * bar), marker_id = (uint)exit };
            }

            int status = _api.TrackCreate(_engine, &desc, markers, out segment.Track);
            segment.Error = status == KlangAbi.KLANG_STATUS_OK ? KlangError.None : KlangResult.MapNative(status);
            if (!Accept(status, "music segment '" + segment.Name + "'")) segment.Track = 0UL;
        }
    }
}
