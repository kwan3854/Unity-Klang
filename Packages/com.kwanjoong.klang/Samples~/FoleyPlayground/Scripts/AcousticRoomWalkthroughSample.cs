#nullable enable
using System;
using UnityEngine;

namespace Klang.Samples.FoleyPlayground
{
    /// <summary>One listener, one moving HRTF event and a four-stem track. Walk along world +Z.</summary>
    public sealed class AcousticRoomWalkthroughSample
    {
        private readonly struct Room
        {
            public readonly KlangId Segment;
            public readonly float Decay, PreDelay, Early, Late;

            public Room(string segment, float decay, float preDelay, float early, float late)
            {
                Segment = KlangId.From(segment);
                Decay = decay;
                PreDelay = preDelay;
                Early = early;
                Late = late;
            }
        }

        // SPEC 02 room presets. All times in the Unity snapshot are seconds, including pre-delay.
        private static readonly Room Yard = new Room("OutdoorYard", 0.2f, 0.032f, 0.18f, 0.025f);
        private static readonly Room Timber = new Room("TimberLivingRoom", 0.52f, 0.012f, 0.45f, 0.18f);
        private static readonly Room Garage = new Room("ConcreteGarage", 2.15f, 0.021f, 0.62f, 0.31f);
        private static readonly Room Bath = new Room("TiledBathroom", 1.38f, 0.005f, 0.68f, 0.34f);
        private static readonly KlangId Source = KlangId.From("Walkthrough/Pulley");
        private static readonly KlangId Track = KlangId.From("Music/Walkthrough");
        private static readonly KlangId Bass = KlangId.From("bass");
        private static readonly KlangId Drums = KlangId.From("drums");
        private static readonly KlangId Chords = KlangId.From("chords");
        private static readonly KlangId Melody = KlangId.From("melody");

        private readonly IKlangEngine _engine;
        private readonly IKlangMusic _music;
        private KlangHandle _source;
        private bool _playingTrack;
        private KlangId _pending, _mixed;
        private uint _sequence;
        private float _blocked;

        public AcousticRoomWalkthroughSample(IKlangEngine engine, IKlangMusic music)
        {
            _engine = engine;
            _music = music;
        }

        /// <summary>Feed world-space motion each frame. Door closure ranges from 0 (open) to 1 (shut).</summary>
        public KlangResult Tick(in KlangListenerPose listener, Vector3 point, Vector3 velocity,
            float closure, float deltaSeconds, in KlangAcousticProbeSnapshot scan = default)
        {
            if (!float.IsFinite(closure) || closure < 0f || closure > 1f ||
                !float.IsFinite(deltaSeconds) || deltaSeconds < 0f || !Valid(point) ||
                !Valid(velocity) || !Valid(listener.Position) || !Valid(listener.Forward) ||
                !Valid(listener.Up) || !Valid(listener.Velocity) ||
                (scan.StructSize != 0 && scan.StructSize != KlangAcousticProbeSnapshot.ExpectedSize))
                return KlangError.InvalidArgument;

            KlangResult result = _engine.SetListener(listener);
            if (result.IsError) return result;

            float z = listener.Position.z;
            var (from, to, doorZ) = z < 3f ? (Yard, Timber, 0f) :
                                    z < 9f ? (Timber, Garage, 6f) : (Garage, Bath, 12f);
            float t = Math.Clamp((z - doorZ + 1f) * 0.5f, 0f, 1f);
            float blend = t * t * (3f - 2f * t);
            result = SendRoom(scan, listener.Position, from, to, blend);
            if (result.IsError) return result;

            if (!_source.IsAssigned)
            {
                // Select Hrtf and loop a mono clip on this event in the bank.
                var start = _engine.Play(new KlangPlayRequest(Source).At(point, velocity));
                if (!start.TryGetValue(out _source)) return start.Error;
            }
            else
            {
                result = _engine.SetMotion(_source, point, velocity);
                if (result.IsError) return CheckSource(result);
            }

            // One door control drives all three portals. Smooth closure faster than reopening.
            bool separated = Zone(z).Segment != Zone(point.z).Segment;
            float target = separated ? closure : 0f;
            float seconds = target > _blocked ? 0.02f : 0.08f;
            _blocked += (target - _blocked) * (1f - MathF.Exp(-deltaSeconds / seconds));
            var path = new KlangObstruction
            {
                Occlusion = 0.9f * _blocked,
                TransmissionLowPassHz = LogBlend(20000f, 800f, _blocked)
            };
            result = _engine.SetObstruction(_source, path);
            return result.IsError ? CheckSource(result) : UpdateMusic(Zone(z).Segment);
        }

        private static bool Valid(Vector3 p) =>
            float.IsFinite(p.x) && float.IsFinite(p.y) && float.IsFinite(p.z);

        private static Room Zone(float z) => z < 0f ? Yard : z < 6f ? Timber : z < 12f ? Garage : Bath;
        private static float Blend(float a, float b, float w) => a + (b - a) * w;
        private static float LogBlend(float a, float b, float w) => a * MathF.Pow(b / a, w);

        private KlangResult SendRoom(KlangAcousticProbeSnapshot room, Vector3 head, in Room a, in Room b, float w)
        {
            // Preserve the scanner's geometry. With no scan, only the authored room settings are available.
            if (room.StructSize == 0)
            {
                room.Confidence = 1f;
                room.Openness = a.Segment == Yard.Segment ? 1f - w : 0f;
            }
            room.StructSize = KlangAcousticProbeSnapshot.ExpectedSize;
            room.Sequence = unchecked(++_sequence);
            room.ListenerX = head.x;
            room.ListenerY = head.y;
            room.ListenerZ = head.z;
            room.Rt60Low = room.Rt60Mid = room.Rt60High = LogBlend(a.Decay, b.Decay, w);
            room.PreDelay = Blend(a.PreDelay, b.PreDelay, w);
            room.EarlyGain = Blend(a.Early, b.Early, w);
            room.LateGain = Blend(a.Late, b.Late, w);
            return _engine.SetRoom(room);
        }

        private KlangResult UpdateMusic(KlangId wanted)
        {
            if (!_playingTrack)
            {
                var start = _music.PlayTrack(Track);
                if (start.IsError) return start.Error;
                _playingTrack = true;
            }

            // Stem gains are fades, not quantized commands. Wait until the audio clock reports the segment.
            if (!_music.TryReadPosition(out var clock) || !clock.Segment.IsValid) return KlangResult.Ok;
            if (_pending.IsValid && _pending != clock.Segment) return KlangResult.Ok;
            _pending = KlangId.None;

            if (_mixed != clock.Segment)
            {
                KlangResult mix = Mix(clock.Segment);
                if (mix.IsError) return mix;
                _mixed = clock.Segment;
            }
            if (wanted == clock.Segment) return KlangResult.Ok;

            KlangResult next = _music.TransitionTo(wanted, KlangQuantize.NextBar);
            if (next.IsOk) _pending = wanted;
            return next;
        }

        private KlangResult Mix(KlangId segment)
        {
            KlangResult gain = _music.SetStemGain(Bass, 0f);
            if (gain.IsError) return gain;
            gain = _music.SetStemGain(Drums, segment == Yard.Segment ? -80f : 0f);
            if (gain.IsError) return gain;
            gain = _music.SetStemGain(Chords, segment == Garage.Segment || segment == Bath.Segment ? 0f : -80f);
            if (gain.IsError) return gain;
            return _music.SetStemGain(Melody, segment == Bath.Segment ? 0f : -80f);
        }

        private KlangResult CheckSource(KlangResult result)
        {
            if (result.Error == KlangError.StaleHandle || result.Error == KlangError.ForeignHandle)
                _source = KlangHandle.None;
            return result;
        }

        public KlangResult Stop()
        {
            KlangResult source = _source.IsAssigned ? CheckSource(_engine.Stop(_source, 0.05f)) : KlangResult.Ok;
            if (source.IsOk) _source = KlangHandle.None;
            KlangResult track = _playingTrack ? _music.StopTrack(0.5f) : KlangResult.Ok;
            if (track.IsOk)
            {
                _playingTrack = false;
                _mixed = _pending = KlangId.None;
            }
            _blocked = 0f;
            return source.IsError ? source : track;
        }
    }
}
