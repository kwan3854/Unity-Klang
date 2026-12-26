#nullable enable
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>The rooms of SPEC_02, in the order of <c>RoomPreset</c> in <c>native/klang-spatial</c>.</summary>
    public enum KlangRoomPreset : byte { OutdoorYard = 0, TimberLivingRoom = 1, TiledBathroom = 2, ConcreteGarage = 3, AtticWood = 4, Hallway = 5 }

    /// <summary>What a room does to sound. Gains are linear.</summary>
    public readonly struct KlangRoomSettings
    {
        public readonly float Rt60Seconds, PreDelaySeconds, DampingHz, LateSend, EarlyGain;

        public KlangRoomSettings(float rt60Seconds, float preDelaySeconds, float dampingHz, float lateSend, float earlyGain)
        {
            Rt60Seconds = rt60Seconds; PreDelaySeconds = preDelaySeconds; DampingHz = dampingHz; LateSend = lateSend; EarlyGain = earlyGain;
        }

        /// <summary>RT60 at 5 kHz over RT60: the <c>HF_RATIO</c> of the native reverb (SPEC_01 section 5.6).</summary>
        public float HighFrequencyRatio
        {
            get
            {
                float ratio = 5000f / DampingHz;
                return Mathf.Clamp(1f / (1f + ratio * ratio), 0.1f, 1f);
            }
        }

        /// <summary>
        /// The settings at a doorway: <paramref name="distance"/> in metres, negative on this side and positive in
        /// <paramref name="next"/>. The change happens within one metre of the door and is the same in both directions.
        /// </summary>
        public KlangRoomSettings Doorway(in KlangRoomSettings next, float distance)
        {
            if (!(distance > -1f)) return this;
            if (distance >= 1f) return next;
            float t = 0.5f * (distance + 1f), weight = t * t * (3f - 2f * t);
            return new KlangRoomSettings(
                Geometric(Rt60Seconds, next.Rt60Seconds, weight), Mathf.Lerp(PreDelaySeconds, next.PreDelaySeconds, weight), Geometric(DampingHz, next.DampingHz, weight),
                Mathf.Lerp(LateSend, next.LateSend, weight), Mathf.Lerp(EarlyGain, next.EarlyGain, weight));
        }

        /// <summary>A room for <see cref="IKlangEngine.SetRoom"/>, for places without a scanner. Distances stay 0: no early taps.</summary>
        public KlangAcousticProbeSnapshot ToProbe(uint sequence) => new KlangAcousticProbeSnapshot
        {
            StructSize = KlangAcousticProbeSnapshot.ExpectedSize, Sequence = sequence, Confidence = 1f,
            Rt60Low = Rt60Seconds, Rt60Mid = Rt60Seconds, Rt60High = Rt60Seconds * HighFrequencyRatio,
            PreDelay = PreDelaySeconds, EarlyGain = EarlyGain, LateGain = LateSend,
        };

        /// <summary>The same room as a fixed reverb for a mixer rack.</summary>
        public KlangReverbDsp ToReverb() => new KlangReverbDsp
        {
            decaySeconds = Rt60Seconds, preDelayMs = PreDelaySeconds * 1000f, damping = 1f - HighFrequencyRatio, wetDb = KlangUnits.Decibels(LateSend), followRoom = false,
        };

        private static float Geometric(float a, float b, float weight) => Mathf.Exp(Mathf.Lerp(Mathf.Log(a), Mathf.Log(b), weight));
    }

    public static class KlangRoomPresets
    {
        public const int Count = 6;

        private static readonly KlangRoomSettings[] Rooms =
        {
            new KlangRoomSettings(0.2f, 0.032f, 9000f, 0.025f, 0.18f),
            new KlangRoomSettings(0.52f, 0.012f, 4600f, 0.18f, 0.45f),
            new KlangRoomSettings(1.38f, 0.005f, 9200f, 0.34f, 0.68f),
            new KlangRoomSettings(2.15f, 0.021f, 6600f, 0.31f, 0.62f),
            new KlangRoomSettings(0.37f, 0.008f, 3500f, 0.13f, 0.38f),
            new KlangRoomSettings(1.05f, 0.016f, 5800f, 0.24f, 0.56f),
        };

        /// <summary>An unknown number reads OutdoorYard, the room of open space.</summary>
        public static ref readonly KlangRoomSettings Get(KlangRoomPreset preset) => ref Rooms[(int)preset < Count ? (int)preset : 0];
    }
}
