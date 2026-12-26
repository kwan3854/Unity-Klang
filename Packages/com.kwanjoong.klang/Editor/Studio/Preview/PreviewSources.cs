#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>What drives a synth layer right now: live parameter values, already smoothed.</summary>
    internal struct PreviewDrive
    {
        public float Velocity01, Wetness, Tension, BrightnessScale, DampingScale;
        /// <summary>0 when nobody set the Mass parameter: the material's own reference mass applies.</summary>
        public float MassKg;
        /// <summary>For scrapes: absolute slide speed and force, or negative to derive them from velocity and mass.</summary>
        public float SlideSpeed, NormalForce;

        public static PreviewDrive Default => new PreviewDrive { Velocity01 = 0.6f, BrightnessScale = 1f, DampingScale = 1f, SlideSpeed = -1f, NormalForce = -1f };
    }

    /// <summary>One mono sound generator. It adds into the buffer and says when it has nothing left to play.</summary>
    internal abstract class PreviewSource
    {
        public bool Finished { get; protected set; }
        public abstract void Render(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float sampleRate);
    }

    internal sealed class SampleSource : PreviewSource
    {
        private readonly PreviewClip _clip;
        private readonly bool _loop;
        private readonly float _fadeIn, _fadeOut, _gain;
        private double _cursor;

        public SampleSource(PreviewClip clip, bool loop = false, float startSeconds = 0f, float fadeIn = 0f, float fadeOut = 0f, float gain = 1f)
        {
            _clip = clip; _loop = loop; _fadeIn = fadeIn; _fadeOut = fadeOut; _gain = gain;
            _cursor = Mathf.Max(0f, startSeconds) * clip.SampleRate;
            Finished = clip.Mono.Length == 0;
        }

        public override void Render(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float sampleRate)
        {
            float[] data = _clip.Mono;
            double step = pitch * _clip.SampleRate / (double)sampleRate, end = data.Length;
            float fadeIn = _fadeIn * _clip.SampleRate, fadeOut = _fadeOut * _clip.SampleRate;
            for (int i = 0; i < frames; i++)
            {
                if (_cursor >= end)
                {
                    if (!_loop) { Finished = true; return; }
                    _cursor -= end;
                }
                int index = (int)_cursor;
                float t = (float)(_cursor - index), a = data[index], b = index + 1 < data.Length ? data[index + 1] : _loop ? data[0] : 0f, g = _gain;
                if (fadeIn > 0f && _cursor < fadeIn && !_loop) g *= (float)(_cursor / fadeIn);
                if (fadeOut > 0f && end - _cursor < fadeOut && !_loop) g *= (float)((end - _cursor) / fadeOut);
                mono[offset + i] += (a + (b - a) * t) * g;
                _cursor += step;
            }
        }
    }

    /// <summary>Which of the three SPEC_02 layers of a contact to render.</summary>
    internal enum ImpactLayer { Transient, Body, Surface }

    /// <summary>Struck resonator bank and its contact pulse, after the "Modal bank" formulas of SPEC_02.</summary>
    internal sealed class ModalSource : PreviewSource
    {
        private readonly float[] _z, _s, _gains, _hz, _t60;
        private readonly float _pole, _pulse, _layerGain;
        private readonly int _length;
        private readonly bool _body;
        private float _excitation;
        private int _age;

        public ModalSource(ImpactLayer layer, KlangMaterialKind striker, KlangMaterialKind target, IReadOnlyList<KlangModalSynthNode.Mode> modes,
            float sizeScale, float dampingScale, float brightness, float hardness01, float strikePosition, in PreviewDrive drive, float sampleRate)
        {
            PreviewMaterial material = PreviewMaterial.Of(target);
            float v = Mathf.Clamp01(drive.Velocity01), wet = Mathf.Clamp01(drive.Wetness);
            float hard = Mathf.Sqrt(Mathf.Clamp01(hardness01) * material.Hardness);
            float b = Mathf.Clamp01((0.25f + 0.75f * Mathf.Sqrt(v)) * hard * (1f - 0.3f * wet) * brightness * drive.BrightnessScale);
            float contact = 0.0001f * Mathf.Pow(80f, 1f - b), cutoff = Mathf.Min(1f / contact, 0.45f * sampleRate);
            _pole = Mathf.Exp(-2f * Mathf.PI * cutoff / sampleRate);
            _body = layer == ImpactLayer.Body;
            _layerGain = (_body ? 0.35f : 0.20f + 0.13f * hard) * Mathf.Sqrt(v);
            // The transient is normalized to a peak of 1, the excitation of the body to an area of 1.
            _pulse = _body ? 1f - _pole : 1f;

            float mass = drive.MassKg > 0f ? Mathf.Clamp(drive.MassKg, 0.01f, 1000f) : material.ReferenceMassKg;
            float pitch = Mathf.Clamp(Mathf.Pow(material.ReferenceMassKg / mass, 1f / 3f), 0.25f, 4f) / Mathf.Max(0.1f, sizeScale);
            int count = _body ? Mathf.Min(16, modes.Count) : 0;
            _z = new float[count]; _s = new float[count]; _gains = new float[count]; _hz = new float[count]; _t60 = new float[count];
            float longest = 0f, sum = 0f;
            for (int i = 0; i < count; i++)
            {
                _hz[i] = Mathf.Max(1f, modes[i].frequencyHz * pitch);
                _t60[i] = Mathf.Max(0.005f, modes[i].t60Seconds * (1f - 0.35f * wet) / Mathf.Max(0.1f, dampingScale * drive.DampingScale));
                float shape = 0.15f + 0.85f * Mathf.Abs(Mathf.Sin(Mathf.PI * (i + 1) * strikePosition));
                _gains[i] = modes[i].relativeGain * shape * Mathf.Pow(0.25f + 0.75f * b, i / (float)Mathf.Max(1, count - 1));
                sum += _gains[i];
                longest = Mathf.Max(longest, _t60[i]);
            }
            for (int i = 0; i < count; i++) _gains[i] /= Mathf.Max(1f, sum);
            _length = _body ? (int)(1.5f * longest * sampleRate) : (int)(contact * 8f * sampleRate) + 64;
        }

        public override void Render(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float sampleRate)
        {
            for (int i = 0; i < frames; i++) mono[offset + i] += Step(i == 0, pitch, sampleRate) * _layerGain;
            for (int m = 0; m < _z.Length; m++) if (Mathf.Abs(_z[m]) + Mathf.Abs(_s[m]) < 1e-15f) { _z[m] = 0f; _s[m] = 0f; }
            if (_age >= _length) Finished = true;
        }

        private float[] _cos = Array.Empty<float>(), _sin = Array.Empty<float>();

        private float Step(bool blockStart, float pitch, float sampleRate)
        {
            if (blockStart) Tune(pitch, sampleRate);
            _excitation = _pole * _excitation + (_age++ == 0 ? _pulse : 0f);
            if (!_body) return _excitation;
            float sum = 0f;
            for (int m = 0; m < _z.Length; m++)
            {
                float z = _z[m], s = _s[m];
                _z[m] = _cos[m] * z - _sin[m] * s + _gains[m] * _excitation;
                _s[m] = _sin[m] * z + _cos[m] * s;
                sum += _z[m];
            }
            return sum;
        }

        private void Tune(float pitch, float sampleRate)
        {
            if (_cos.Length != _z.Length) { _cos = new float[_z.Length]; _sin = new float[_z.Length]; }
            for (int m = 0; m < _z.Length; m++)
            {
                float hz = _hz[m] * pitch, radius = hz >= 0.45f * sampleRate ? 0f : Mathf.Pow(0.001f, 1f / (_t60[m] * sampleRate));
                _cos[m] = radius * Mathf.Cos(2f * Mathf.PI * hz / sampleRate);
                _sin[m] = radius * Mathf.Sin(2f * Mathf.PI * hz / sampleRate);
            }
        }
    }

    /// <summary>What lies on the target: a water burst, or eight seeded noise grains (SPEC_02, layer slot 2).</summary>
    internal sealed class SurfaceSource : PreviewSource
    {
        private readonly float[] _data;
        private int _cursor;

        public SurfaceSource(KlangSurfaceModifier modifier, in PreviewDrive drive, uint seed, float sampleRate)
        {
            _data = Array.Empty<float>();
            float wet = modifier == KlangSurfaceModifier.Wet ? Mathf.Max(0.2f, drive.Wetness) : drive.Wetness;
            float weight = modifier switch
            {
                KlangSurfaceModifier.Wet => 0.32f * wet, KlangSurfaceModifier.Gravel => 0.26f, KlangSurfaceModifier.Snow => 0.21f,
                KlangSurfaceModifier.Grass => 0.17f, KlangSurfaceModifier.Dust => 0.11f, _ => 0f,
            };
            Finished = weight <= 0f;
            if (Finished) return;

            float gain = weight * Mathf.Sqrt(Mathf.Clamp01(drive.Velocity01));
            var random = new XorShift(seed);
            _data = new float[(int)(0.16f * sampleRate)];
            bool water = modifier == KlangSurfaceModifier.Wet;
            int grains = water ? Mathf.Clamp(Mathf.CeilToInt(16f * Mathf.Sqrt(wet)), 1, 16) : 8;
            float band = modifier switch { KlangSurfaceModifier.Gravel => 3600f, KlangSurfaceModifier.Snow => 620f, KlangSurfaceModifier.Grass => 2300f, _ => 950f };
            for (int g = 0; g < grains; g++)
            {
                int start = (int)(random.Unit() * (water ? 0.08f : 0.06f) * sampleRate), length = (int)((water ? 0.06f : 0.02f) * sampleRate);
                float hz = 420f * Mathf.Pow(2f, 1.5f * (random.Signed() + 1f)), phase = 0f;
                Biquad filter = Biquad.BandPass(band, 1f, sampleRate);
                for (int i = 0; i < length && start + i < _data.Length; i++)
                {
                    float t = i / (float)length, value;
                    if (water)
                    {
                        phase += hz * (1f + 0.3f * Mathf.Min(1f, i / (0.045f * sampleRate))) / sampleRate;
                        value = Mathf.Sin(2f * Mathf.PI * phase) * Mathf.Pow(0.001f, t) * 0.4f;
                    }
                    else value = filter.Process(random.Signed()) * (0.5f - 0.5f * Mathf.Cos(2f * Mathf.PI * t));
                    _data[start + i] += value * gain;
                }
            }
        }

        public override void Render(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float sampleRate)
        {
            for (int i = 0; i < frames && _cursor < _data.Length; i++) mono[offset + i] += _data[_cursor++];
            Finished = _cursor >= _data.Length;
        }
    }

    /// <summary>Scrape, rope, water, wind, air jet and gibberish, after the drive maps of SPEC_02 section 2.</summary>
    internal sealed class ContinuousSource : PreviewSource
    {
        private readonly KlangContinuousSynthNode _node;
        private readonly IReadOnlyList<KlangModalSynthNode.Mode> _modes;
        private readonly float[] _z = new float[8], _s = new float[8];
        private XorShift _random;
        private Biquad _band, _formant1, _formant2, _formant3;
        private float _phase, _excitation, _bubblePhase, _bubbleAge = 1f, _bubbleHz, _brown, _syllable;

        public ContinuousSource(KlangContinuousSynthNode node, uint seed, IReadOnlyList<KlangModalSynthNode.Mode>? modes = null)
        {
            _node = node; _random = new XorShift(seed);
            _modes = modes ?? PreviewMaterial.Of(node.body).Modes;
        }

        public override void Render(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float sampleRate)
        {
            switch (_node.model)
            {
                case KlangContinuousSynthNode.Model.Friction:
                case KlangContinuousSynthNode.Model.RopeCreak: Friction(mono, offset, frames, pitch, drive, sampleRate); break;
                case KlangContinuousSynthNode.Model.Gibberish: Gibberish(mono, offset, frames, pitch, sampleRate); break;
                default: Flow(mono, offset, frames, pitch, drive, sampleRate); break;
            }
        }

        private void Friction(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float fs)
        {
            float speed = drive.SlideSpeed >= 0f ? Mathf.Min(8f, drive.SlideSpeed) : 2f * drive.Velocity01;
            float newtons = drive.NormalForce >= 0f ? drive.NormalForce : (drive.MassKg > 0f ? drive.MassKg : 4f) * 9.81f;
            float rough = Mathf.Clamp01(_node.roughness), tension = Mathf.Clamp01(Mathf.Max(_node.tension, drive.Tension));
            float power = Mathf.Sqrt(speed / (speed + 0.15f) * Mathf.Clamp01(newtons / 500f));
            float slips = Mathf.Min(900f, speed * (35f + 190f * rough) * (1f + tension)), impulse = power * (0.2f + 0.6f * tension), noise = power * rough * 0.35f;
            _band.Retune(Biquad.BandPass(200f + 300f * speed + 2400f * rough + 1100f * tension, 1f + 3f * tension, fs));
            float body = pitch * (1f + 0.45f * tension);
            int count = Mathf.Min(8, _modes.Count);
            Span<float> cos = stackalloc float[8], sin = stackalloc float[8];
            float sumGain = 0f;
            for (int m = 0; m < count; m++)
            {
                float hz = _modes[m].frequencyHz * body, radius = hz >= 0.45f * fs ? 0f : Mathf.Pow(0.001f, 1f / (Mathf.Max(0.005f, _modes[m].t60Seconds) * fs));
                cos[m] = radius * Mathf.Cos(2f * Mathf.PI * hz / fs); sin[m] = radius * Mathf.Sin(2f * Mathf.PI * hz / fs);
                sumGain += _modes[m].relativeGain;
            }
            for (int i = 0; i < frames; i++)
            {
                _phase += slips / fs;
                float pulse = 0f;
                if (_phase >= 1f) { _phase -= 1f; pulse = impulse * (1f + 0.2f * _random.Signed()); }
                _excitation = _excitation * 0.55f + 0.45f * (pulse + noise * _band.Process(_random.Signed()));
                float sum = 0f;
                for (int m = 0; m < count; m++)
                {
                    float z = _z[m], s = _s[m];
                    _z[m] = cos[m] * z - sin[m] * s + _modes[m].relativeGain * _excitation;
                    _s[m] = sin[m] * z + cos[m] * s;
                    sum += _z[m];
                }
                mono[offset + i] += sum / Mathf.Max(1f, sumGain) * 0.6f + _excitation * 0.25f;
            }
            _band.Flush();
        }

        private void Flow(float[] mono, int offset, int frames, float pitch, in PreviewDrive drive, float fs)
        {
            bool water = _node.model == KlangContinuousSynthNode.Model.Water, wind = _node.model == KlangContinuousSynthNode.Model.Wind;
            float flow = Mathf.Sqrt(Mathf.Clamp01(_node.flowLitresPerSecond * (0.4f + drive.Velocity01) / 20f)), pressure = Mathf.Sqrt(Mathf.Clamp01(_node.nozzlePressureKpa / 600f));
            float turbulence = flow * (0.18f + 0.4f * pressure) * (0.6f + 0.8f * Mathf.Clamp01(_node.turbulence)) * 3f, pink = water ? 0.55f : wind ? 0.18f : 0.9f;
            float bubbles = water ? 88f * flow : 0f, brownPole = Mathf.Exp(-2f * Mathf.PI * 24f / fs);
            _band.Retune(Biquad.BandPass((water ? 370f : wind ? 160f : 1800f) * (1f + flow + 2f * pressure) * pitch, 0.8f, fs));
            for (int i = 0; i < frames; i++)
            {
                float white = _random.Signed();
                _brown = white + (_brown - white) * brownPole;
                float value = _band.Process(Mathf.Lerp(_brown * 18f, white, pink)) * turbulence;
                _bubblePhase += bubbles / fs;
                if (_bubblePhase >= 1f) { _bubblePhase -= 1f; _bubbleAge = 0f; _bubbleHz = 420f * Mathf.Pow(2f, 1.5f * (_random.Signed() + 1f)) * pitch; _phase = 0f; }
                if (_bubbleAge < 0.06f)
                {
                    _phase += _bubbleHz * (1f + 0.3f * Mathf.Min(1f, _bubbleAge / 0.045f)) / fs;
                    value += Mathf.Sin(2f * Mathf.PI * _phase) * Mathf.Pow(0.001f, _bubbleAge / 0.06f) * 0.12f * flow;
                    _bubbleAge += 1f / fs;
                }
                mono[offset + i] += value;
            }
            _band.Flush();
        }

        private void Gibberish(float[] mono, int offset, int frames, float pitch, float fs)
        {
            float rate = Mathf.Max(0.5f, _node.syllablesPerSecond);
            float open = 0.5f + 0.5f * Mathf.Sin(_syllable * 2.4f), shift = Mathf.Max(0.3f, _node.formantShift);
            float f1 = Mathf.Lerp(420f, 800f, open) * shift, f2 = Mathf.Lerp(1750f, 1200f, open) * shift, f3 = 2600f * shift;
            _formant1.Retune(Biquad.BandPass(f1, f1 / 90f, fs)); _formant2.Retune(Biquad.BandPass(f2, f2 / 120f, fs)); _formant3.Retune(Biquad.BandPass(f3, f3 / 180f, fs));
            for (int i = 0; i < frames; i++)
            {
                _syllable += rate / fs;
                float t = _syllable - Mathf.Floor(_syllable), seconds = t / rate, remaining = (1f - t) / rate;
                float envelope = Mathf.Min(1f, seconds / 0.008f) * Mathf.Min(1f, Mathf.Max(0f, remaining - 0.03f) / 0.018f);
                float hz = _node.pitchHz * pitch * Mathf.Pow(2f, (5f * Mathf.Sin(t * Mathf.PI) - 1f) / 12f);
                _phase = Mathf.Repeat(_phase + hz / fs, 1f);
                float glottal = _phase < 0.55f ? Mathf.Sin(Mathf.PI * _phase / 0.55f) : 0f;
                float source = Mathf.Lerp(glottal * glottal - 0.275f, _random.Signed() * 0.6f, Mathf.Clamp01(_node.breathiness)) * envelope;
                mono[offset + i] += (_formant1.Process(source) + 0.55f * _formant2.Process(source) + 0.28f * _formant3.Process(source)) * 0.8f;
            }
            _formant1.Flush(); _formant2.Flush(); _formant3.Flush();
        }
    }
}
