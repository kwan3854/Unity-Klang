#nullable enable
using System;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>RBJ cookbook biquad, transposed direct form II. The mixer's EQ curve is drawn from the same coefficients.</summary>
    internal struct Biquad
    {
        public float B0, B1, B2, A1, A2;
        private float _z1, _z2;

        public static Biquad Identity => new Biquad { B0 = 1f };

        public float Process(float x)
        {
            float y = B0 * x + _z1;
            _z1 = B1 * x - A1 * y + _z2;
            _z2 = B2 * x - A2 * y;
            return y;
        }

        /// <summary>Takes new coefficients and keeps the filter state, so a moving band does not click.</summary>
        public void Retune(in Biquad other) { B0 = other.B0; B1 = other.B1; B2 = other.B2; A1 = other.A1; A2 = other.A2; }

        public void Flush()
        {
            if (!(Math.Abs(_z1) > 1e-20f)) _z1 = 0f;
            if (!(Math.Abs(_z2) > 1e-20f)) _z2 = 0f;
        }

        public readonly float MagnitudeDb(float hz, float sampleRate)
        {
            double w = 2.0 * Math.PI * hz / sampleRate, c1 = Math.Cos(w), s1 = Math.Sin(w), c2 = Math.Cos(2 * w), s2 = Math.Sin(2 * w);
            double nr = B0 + B1 * c1 + B2 * c2, ni = B1 * s1 + B2 * s2, dr = 1 + A1 * c1 + A2 * c2, di = A1 * s1 + A2 * s2;
            return (float)(10.0 * Math.Log10(Math.Max(1e-12, (nr * nr + ni * ni) / Math.Max(1e-12, dr * dr + di * di))));
        }

        public static Biquad Design(KlangEqDsp.Shape shape, float hz, float gainDb, float q, float sampleRate)
        {
            double w = 2.0 * Math.PI * Mathf.Clamp(hz, 10f, 0.45f * sampleRate) / sampleRate, cos = Math.Cos(w), sin = Math.Sin(w);
            double alpha = sin / (2.0 * Math.Max(0.1f, q)), a = Math.Pow(10.0, gainDb / 40.0), k = 2.0 * Math.Sqrt(a) * alpha;
            switch (shape)
            {
                case KlangEqDsp.Shape.LowShelf:
                    return Normalize(a * (a + 1 - (a - 1) * cos + k), 2 * a * (a - 1 - (a + 1) * cos), a * (a + 1 - (a - 1) * cos - k),
                        a + 1 + (a - 1) * cos + k, -2 * (a - 1 + (a + 1) * cos), a + 1 + (a - 1) * cos - k);
                case KlangEqDsp.Shape.HighShelf:
                    return Normalize(a * (a + 1 + (a - 1) * cos + k), -2 * a * (a - 1 + (a + 1) * cos), a * (a + 1 + (a - 1) * cos - k),
                        a + 1 - (a - 1) * cos + k, 2 * (a - 1 - (a + 1) * cos), a + 1 - (a - 1) * cos - k);
                case KlangEqDsp.Shape.LowPass:
                    return Normalize((1 - cos) / 2, 1 - cos, (1 - cos) / 2, 1 + alpha, -2 * cos, 1 - alpha);
                case KlangEqDsp.Shape.HighPass:
                    return Normalize((1 + cos) / 2, -(1 + cos), (1 + cos) / 2, 1 + alpha, -2 * cos, 1 - alpha);
                default:
                    return Normalize(1 + alpha * a, -2 * cos, 1 - alpha * a, 1 + alpha / a, -2 * cos, 1 - alpha / a);
            }
        }

        public static Biquad BandPass(float hz, float q, float sampleRate)
        {
            double w = 2.0 * Math.PI * Mathf.Clamp(hz, 10f, 0.45f * sampleRate) / sampleRate, alpha = Math.Sin(w) / (2.0 * q);
            return Normalize(alpha, 0, -alpha, 1 + alpha, -2 * Math.Cos(w), 1 - alpha);
        }

        /// <summary>The two ITU-R BS.1770 weighting stages, derived for any sample rate.</summary>
        public static void KWeighting(float sampleRate, out Biquad shelf, out Biquad highPass)
        {
            shelf = Design(KlangEqDsp.Shape.HighShelf, 1681.97f, 4f, 0.7072f, sampleRate);
            highPass = Design(KlangEqDsp.Shape.HighPass, 38.13f, 0f, 0.5003f, sampleRate);
        }

        private static Biquad Normalize(double b0, double b1, double b2, double a0, double a1, double a2)
            => new Biquad { B0 = (float)(b0 / a0), B1 = (float)(b1 / a0), B2 = (float)(b2 / a0), A1 = (float)(a1 / a0), A2 = (float)(a2 / a0) };
    }

    /// <summary>The state of one rack slot. Parameters are read from the asset on every block, so an edit is audible at once.</summary>
    internal abstract class PreviewEffect
    {
        public float GainReductionDb { get; protected set; }
        public abstract void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate);

        public static PreviewEffect? Create(KlangDsp settings) => settings switch
        {
            KlangEqDsp _ => new EqEffect(),
            KlangCompressorDsp _ => new CompressorEffect(),
            KlangReverbDsp _ => new ReverbEffect(),
            KlangDelayDsp _ => new DelayEffect(),
            KlangSaturatorDsp _ => new SaturatorEffect(),
            KlangRadioDsp _ => new RadioEffect(),
            _ => null,
        };

        protected static float Coefficient(float seconds, float sampleRate) => Mathf.Exp(-1f / Mathf.Max(1f, seconds * sampleRate));
        protected static float Linear(float db) => Mathf.Pow(10f, db / 20f);

        private sealed class EqEffect : PreviewEffect
        {
            private readonly Biquad[] _left = new Biquad[4], _right = new Biquad[4];

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var eq = (KlangEqDsp)settings;
                for (int b = 0; b < Mathf.Min(4, eq.bands.Count); b++)
                {
                    KlangEqDsp.Band band = eq.bands[b];
                    Biquad design = Biquad.Design(band.shape, band.frequencyHz, band.gainDb, band.q, sampleRate);
                    _left[b].Retune(design); _right[b].Retune(design);
                    for (int i = 0; i < frames; i++)
                    {
                        stereo[i * 2] = _left[b].Process(stereo[i * 2]);
                        stereo[i * 2 + 1] = _right[b].Process(stereo[i * 2 + 1]);
                    }
                    _left[b].Flush(); _right[b].Flush();
                }
            }
        }

        private sealed class CompressorEffect : PreviewEffect
        {
            private float _envelopeDb;

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var c = (KlangCompressorDsp)settings;
                float attack = Coefficient(c.attackMs * 0.001f, sampleRate), release = Coefficient(c.releaseMs * 0.001f, sampleRate), makeup = Linear(c.makeupDb);
                for (int i = 0; i < frames; i++)
                {
                    float peak = Mathf.Max(Mathf.Abs(stereo[i * 2]), Mathf.Abs(stereo[i * 2 + 1]));
                    float target = PreviewMath.CompressorReductionDb(c, PreviewMath.ToDb(peak));
                    _envelopeDb = target + (_envelopeDb - target) * (target > _envelopeDb ? attack : release);
                    float gain = Linear(-_envelopeDb) * makeup;
                    stereo[i * 2] *= gain; stereo[i * 2 + 1] *= gain;
                }
                GainReductionDb = _envelopeDb;
            }
        }

        private sealed class ReverbEffect : PreviewEffect
        {
            private static readonly int[] Lengths = { 1423, 1609, 1787, 2003, 2203, 2399, 2617, 2819 };
            private readonly float[][] _lines = new float[8][];
            private readonly float[] _damped = new float[8], _out = new float[8], _loss = new float[8], _preDelay = new float[24000];
            private readonly int[] _cursor = new int[8];
            private int _pre;

            public ReverbEffect() { for (int i = 0; i < 8; i++) _lines[i] = new float[Lengths[i]]; }

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var r = (KlangReverbDsp)settings;
                float wet = Linear(r.wetDb), damping = Mathf.Clamp(r.damping, 0f, 0.95f), decay = Mathf.Max(0.05f, r.decaySeconds);
                int pre = Mathf.Clamp((int)(r.preDelayMs * 0.001f * sampleRate), 0, _preDelay.Length - 1);
                // Each line loses exactly 60 dB in the decay time.
                for (int k = 0; k < 8; k++) _loss[k] = Mathf.Pow(0.001f, Lengths[k] / (decay * sampleRate));
                for (int i = 0; i < frames; i++)
                {
                    _preDelay[_pre] = (stereo[i * 2] + stereo[i * 2 + 1]) * 0.25f;
                    float input = _preDelay[(_pre - pre + _preDelay.Length) % _preDelay.Length];
                    _pre = (_pre + 1) % _preDelay.Length;

                    float sum = 0f;
                    for (int k = 0; k < 8; k++) { _out[k] = _lines[k][_cursor[k]]; sum += _out[k]; }
                    float left = 0f, right = 0f;
                    for (int k = 0; k < 8; k++)
                    {
                        // Householder feedback: x - 2/8 * sum(x).
                        float feedback = (_out[k] - 0.25f * sum) * _loss[k];
                        _damped[k] = feedback + (_damped[k] - feedback) * damping;
                        float v = input + _damped[k];
                        _lines[k][_cursor[k]] = Math.Abs(v) > 1e-15f ? v : 0f;
                        _cursor[k] = (_cursor[k] + 1) % Lengths[k];
                        if ((k & 1) == 0) left += _out[k]; else right += _out[k];
                    }
                    stereo[i * 2] += left * wet; stereo[i * 2 + 1] += right * wet;
                }
            }
        }

        private sealed class DelayEffect : PreviewEffect
        {
            private readonly float[] _line = new float[192000];
            private int _cursor;

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var d = (KlangDelayDsp)settings;
                int length = Mathf.Clamp((int)(d.timeMs * 0.001f * sampleRate), 1, _line.Length / 2 - 1) * 2;
                float wet = Linear(d.wetDb), feedback = Mathf.Clamp(d.feedback, 0f, 0.95f);
                for (int i = 0; i < frames * 2; i++)
                {
                    float echo = _line[(_cursor - length + _line.Length) % _line.Length];
                    _line[_cursor] = stereo[i] + echo * feedback;
                    _cursor = (_cursor + 1) % _line.Length;
                    stereo[i] += echo * wet;
                }
            }
        }

        private sealed class SaturatorEffect : PreviewEffect
        {
            private float _left, _right;

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var s = (KlangSaturatorDsp)settings;
                float drive = Linear(s.driveDb), output = Linear(s.outputDb) / Mathf.Sqrt(Mathf.Max(1f, drive));
                float tone = Mathf.Exp(-2f * Mathf.PI * Mathf.Clamp(s.toneHz, 100f, 0.45f * sampleRate) / sampleRate);
                for (int i = 0; i < frames; i++)
                {
                    float l = (float)Math.Tanh(stereo[i * 2] * drive), r = (float)Math.Tanh(stereo[i * 2 + 1] * drive);
                    _left = l + (_left - l) * tone; _right = r + (_right - r) * tone;
                    stereo[i * 2] = _left * output; stereo[i * 2 + 1] = _right * output;
                }
            }
        }

        private sealed class RadioEffect : PreviewEffect
        {
            private Biquad _low, _high;
            private XorShift _noise = new XorShift(0x5EED);

            public override void Process(KlangDsp settings, float[] stereo, int frames, float sampleRate)
            {
                var r = (KlangRadioDsp)settings;
                _low.Retune(Biquad.Design(KlangEqDsp.Shape.HighPass, r.lowCutHz, 0f, 0.707f, sampleRate));
                _high.Retune(Biquad.Design(KlangEqDsp.Shape.LowPass, r.highCutHz, 0f, 0.707f, sampleRate));
                float drive = 1f + 8f * Mathf.Clamp01(r.drive), noise = Linear(r.noiseDb), makeup = 1f / Mathf.Sqrt(drive);
                for (int i = 0; i < frames; i++)
                {
                    float input = (stereo[i * 2] + stereo[i * 2 + 1]) * 0.5f;
                    // The noise follows the signal, so an idle bus falls silent and the preview can stop.
                    float x = (float)Math.Tanh((input + _noise.Signed() * noise * Mathf.Min(1f, Mathf.Abs(input) * 20f)) * drive) * makeup;
                    x = _high.Process(_low.Process(x));
                    stereo[i * 2] = x; stereo[i * 2 + 1] = x;
                }
                _low.Flush(); _high.Flush();
            }
        }
    }

    /// <summary>The generator SPEC_02 asks for: shifts 13, 17, 5, and never a zero state.</summary>
    internal struct XorShift
    {
        private uint _state;
        public XorShift(uint seed) => _state = seed == 0 ? 1u : seed;
        public uint Next() { _state ^= _state << 13; _state ^= _state >> 17; _state ^= _state << 5; return _state; }
        /// <summary>0 (included) to 1 (excluded).</summary>
        public float Unit() => (Next() >> 8) * (1f / 16777216f);
        public float Signed() => Unit() * 2f - 1f;
        /// <summary>Multiply-high choice of 0..count-1.</summary>
        public int Pick(int count) => (int)(((ulong)Next() * (ulong)Math.Max(1, count)) >> 32);
        public float Range(in KlangRange range) => Mathf.Lerp(range.min, range.max, Unit());
    }

    internal static class PreviewMath
    {
        public const float SilenceDb = -144f;
        public static float ToDb(float linear) => linear > 6.3e-8f ? 20f * Mathf.Log10(linear) : SilenceDb;
        public static float ToLinear(float db) => db <= -80f ? 0f : Mathf.Pow(10f, db / 20f);

        /// <summary>Static curve of the compressor with its soft knee: reduction in dB for an input level.</summary>
        public static float CompressorReductionDb(KlangCompressorDsp c, float inputDb)
        {
            float over = inputDb - c.thresholdDb, slope = 1f - 1f / Mathf.Max(1f, c.ratio), knee = Mathf.Max(0f, c.kneeDb);
            if (2f * over < -knee) return 0f;
            if (knee > 0f && 2f * Mathf.Abs(over) <= knee) return slope * (over + knee * 0.5f) * (over + knee * 0.5f) / (2f * knee);
            return slope * Mathf.Max(0f, over);
        }
    }
}
