#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>One sounding leaf of an event graph and the way down to it. Gains are read from the live nodes on every block.</summary>
    internal sealed class PreviewLayer
    {
        public struct Step { public KlangNode Node; public KlangBlendNode? Blend; public int ChildIndex; }

        public readonly PreviewSource Source;
        public readonly Step[] Path;
        public int DelayFrames;
        public float GainDb;
        private float _last = -1f;

        public PreviewLayer(PreviewSource source, Step[] path, int delayFrames) { Source = source; Path = path; DelayFrames = delayFrames; }

        public void Render(PreviewVoice voice, float[] scratch, float[] mix, int frames, float pitch, in PreviewDrive drive, float sampleRate)
        {
            if (Source.Finished) return;
            int offset = Mathf.Min(frames, DelayFrames);
            DelayFrames -= offset;
            if (offset >= frames) return;

            float gainDb = GainDb, weight = 1f, semitones = 0f;
            foreach (Step step in Path)
            {
                gainDb += step.Node.gainDb + voice.Curve(KlangRtpcCurve.Target.GainDb, step.Node.id, 0f);
                semitones += voice.Curve(KlangRtpcCurve.Target.PitchSemitones, step.Node.id, 0f);
                weight *= voice.Curve(KlangRtpcCurve.Target.NodeWeight, step.Node.id, 1f);
                if (step.Blend != null) weight *= EventGraph.BlendWeight(step.Blend, step.ChildIndex, voice.Parameter(KlangRtpcId.From(step.Blend.parameter)));
            }
            float gain = PreviewMath.ToLinear(gainDb) * Mathf.Max(0f, weight), from = _last < 0f ? gain : _last;
            _last = gain;
            Array.Clear(scratch, 0, frames);
            Source.Render(scratch, offset, frames - offset, pitch * Mathf.Pow(2f, semitones / 12f), drive, sampleRate);
            for (int i = 0; i < frames; i++) mix[i] += scratch[i] * Mathf.Lerp(from, gain, i / (float)frames);
        }
    }

    internal sealed class PreviewVoice
    {
        public KlangHandle Handle;
        public KlangId Event;
        public KlangEventSO? Asset;
        public KlangBusKind Bus;
        public Vector3 Position, Velocity;
        public bool HasPosition, Paused;
        public float GainDb, PitchSemitones, SendDb = -80f, Audibility;
        public KlangObstruction Obstruction = new KlangObstruction { TransmissionLowPassHz = 20000f };
        public PreviewDrive Drive = PreviewDrive.Default;
        public readonly List<PreviewLayer> Layers = new List<PreviewLayer>();
        public readonly Dictionary<ulong, float> Parameters = new Dictionary<ulong, float>();
        public Dictionary<ulong, float>? Globals;
        private readonly Dictionary<ulong, float> _smoothed = new Dictionary<ulong, float>();
        private float _fade = 1f, _fadeStep, _left = -1f, _right = -1f, _lowPass, _highPass;

        public bool Finished { get; private set; }
        public bool Stopping => _fadeStep > 0f;

        public void Stop(float seconds, float sampleRate)
        {
            _fadeStep = 1f / Mathf.Max(64f, seconds * sampleRate);
            if (_stoppedAt < 0) _stoppedAt = Age;
        }

        /// <summary>Instance value, then the global value, then 0. Smoothed per block while playing.</summary>
        public float Parameter(KlangRtpcId id)
        {
            if (_smoothed.TryGetValue(id.Value, out float value)) return value;
            return Raw(id.Value);
        }

        private float Raw(ulong id) => Parameters.TryGetValue(id, out float value) || Globals != null && Globals.TryGetValue(id, out value) ? value : 0f;
        private bool IsSet(KlangRtpcId id) => Parameters.ContainsKey(id.Value) || Globals != null && Globals.ContainsKey(id.Value);

        /// <summary>Product (weights) or sum (everything else) of the event's curves for one target and node.</summary>
        public float Curve(KlangRtpcCurve.Target target, int nodeId, float neutral)
        {
            if (Asset == null) return neutral;
            float value = neutral;
            foreach (KlangRtpcCurve curve in Asset.parameters)
            {
                if (curve.target != target || curve.nodeId != nodeId) continue;
                float y = curve.curve.Evaluate(Parameter(KlangRtpcId.From(curve.parameter)));
                bool multiply = target == KlangRtpcCurve.Target.NodeWeight || target == KlangRtpcCurve.Target.SynthBrightness || target == KlangRtpcCurve.Target.SynthDamping;
                value = multiply ? value * y : value + y;
            }

            bool scales = target == KlangRtpcCurve.Target.NodeWeight || target == KlangRtpcCurve.Target.SynthBrightness || target == KlangRtpcCurve.Target.SynthDamping;
            float moved = Modulation(target, nodeId);
            if (moved == 0f) return value;
            return !scales ? value + moved : value * (target == KlangRtpcCurve.Target.NodeWeight ? Mathf.Clamp01(1f + moved) : Mathf.Max(0.1f, 1f + moved));
        }

        /// <summary>Frames since the start, and of the engine: a free-running LFO follows the second one.</summary>
        public long Age, Clock;
        public ulong Seed = 1;
        private long _stoppedAt = -1;

        /// <summary>Sum of the modulators on one target, in its own unit. Filters move in octaves.</summary>
        private float Modulation(KlangRtpcCurve.Target target, int nodeId)
        {
            float sum = 0f;
            if (Asset == null || _rate <= 0f) return sum;
            for (int i = 0; i < Asset.modulators.Count; i++)
            {
                KlangModulatorRoute? route = Asset.modulators[i];
                if (route == null || route.modulator == null || route.target != target || route.nodeId != nodeId) continue;
                KlangModulatorSO m = route.modulator;
                sum += route.amount * ModulatorShape.At(m, (m.freeRun ? Clock : Age) / (double)_rate, Seed + (ulong)i * 0x10001UL, _stoppedAt < 0 ? -1.0 : _stoppedAt / (double)_rate);
            }

            return sum;
        }

        private float _rate;

        private float Cutoff(KlangRtpcCurve.Target target, float neutral)
        {
            float value = neutral;
            if (Asset != null)
                foreach (KlangRtpcCurve curve in Asset.parameters)
                    if (curve.target == target && curve.nodeId == 0) { value = curve.curve.Evaluate(Parameter(KlangRtpcId.From(curve.parameter))); break; }
            float octaves = Modulation(target, 0);
            return octaves == 0f ? value : Mathf.Clamp(Mathf.Max(20f, value) * Mathf.Pow(2f, octaves), 20f, 20000f);
        }

        private void Smooth(float seconds)
        {
            foreach (KeyValuePair<ulong, float> pair in Parameters)
                _smoothed[pair.Key] = _smoothed.TryGetValue(pair.Key, out float old) ? Mathf.Lerp(old, pair.Value, 1f - Mathf.Exp(-seconds / 0.02f)) : pair.Value;
        }

        /// <summary>Adds one block to the bus and to the reverb send.</summary>
        public void Render(float[] scratch, float[] mono, float[] bus, float[] send, int frames, float sampleRate, in KlangListenerPose listener)
        {
            if (Paused) return;
            _rate = sampleRate;
            Smooth(frames / sampleRate);
            PreviewDrive drive = Drive;
            if (IsSet(KlangRtpcId.Velocity)) drive.Velocity01 = Parameter(KlangRtpcId.Velocity);
            if (IsSet(KlangRtpcId.Mass)) drive.MassKg = Parameter(KlangRtpcId.Mass);
            if (IsSet(KlangRtpcId.Wetness)) drive.Wetness = Parameter(KlangRtpcId.Wetness);
            if (IsSet(KlangRtpcId.Tension)) drive.Tension = Parameter(KlangRtpcId.Tension);
            drive.BrightnessScale *= Curve(KlangRtpcCurve.Target.SynthBrightness, 0, 1f);
            drive.DampingScale *= Curve(KlangRtpcCurve.Target.SynthDamping, 0, 1f);

            float pitch = Mathf.Pow(2f, (PitchSemitones + Curve(KlangRtpcCurve.Target.PitchSemitones, 0, 0f)) / 12f);
            Array.Clear(mono, 0, frames);
            bool any = false;
            foreach (PreviewLayer layer in Layers)
            {
                layer.Render(this, scratch, mono, frames, pitch, drive, sampleRate);
                any |= !layer.Source.Finished;
            }

            float gain = PreviewMath.ToLinear(GainDb + Curve(KlangRtpcCurve.Target.GainDb, 0, 0f)) * (1f - Mathf.Clamp01(Obstruction.Occlusion));
            float pan = 0f;
            if (HasPosition)
            {
                Vector3 toSource = Position - listener.Position;
                float distance = toSource.magnitude, near = Asset != null && Asset.attenuation != null ? Asset.attenuation.minDistance : 1f;
                gain *= near / Mathf.Max(near, distance);
                if (distance > 1e-3f) pan = Mathf.Clamp(Vector3.Dot(toSource / distance, Vector3.Cross(listener.Up, listener.Forward)), -1f, 1f) * 0.8f;
            }
            float left = gain * Mathf.Cos((pan + 1f) * Mathf.PI / 4f) * 1.41421356f, right = gain * Mathf.Sin((pan + 1f) * Mathf.PI / 4f) * 1.41421356f;
            float fromLeft = _left < 0f ? left : _left, fromRight = _right < 0f ? right : _right;
            _left = left; _right = right;

            float low = Mathf.Min(Cutoff(KlangRtpcCurve.Target.LowPassHz, 20000f), Obstruction.TransmissionLowPassHz > 0f ? Obstruction.TransmissionLowPassHz : 20000f);
            float high = Cutoff(KlangRtpcCurve.Target.HighPassHz, 0f);
            float lowPole = low >= 19999f ? 0f : Mathf.Exp(-2f * Mathf.PI * Mathf.Max(20f, low) / sampleRate), highPole = high <= 0f ? 1f : Mathf.Exp(-2f * Mathf.PI * high / sampleRate);
            float sendGain = PreviewMath.ToLinear(SendDb + Curve(KlangRtpcCurve.Target.ReverbSendDb, 0, 0f)), peak = 0f;
            for (int i = 0; i < frames; i++)
            {
                float x = mono[i];
                _lowPass = x + (_lowPass - x) * lowPole; x = _lowPass;
                if (high > 0f) { _highPass = x + (_highPass - x) * highPole; x -= _highPass; }
                x *= _fade;
                if (_fadeStep > 0f) _fade = Mathf.Max(0f, _fade - _fadeStep);
                float t = i / (float)frames, l = x * Mathf.Lerp(fromLeft, left, t), r = x * Mathf.Lerp(fromRight, right, t);
                bus[i * 2] += l; bus[i * 2 + 1] += r;
                send[i * 2] += l * sendGain; send[i * 2 + 1] += r * sendGain;
                peak = Mathf.Max(peak, Mathf.Max(Mathf.Abs(l), Mathf.Abs(r)));
            }
            Age += frames;
            Audibility = Mathf.Max(peak, Audibility * 0.9f);
            Finished = !any || Stopping && _fade <= 0f;
        }
    }
}
