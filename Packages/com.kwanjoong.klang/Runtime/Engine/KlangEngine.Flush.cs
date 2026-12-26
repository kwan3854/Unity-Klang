#nullable enable
using System;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private int _commandCount, _spatialCount;

        private float ReadParameter(int index, KlangEventData data, int local)
        {
            TryReadParameter(index, data, local, out float value);
            return value;
        }

        /// <summary>The instance's own value, else the global one, else the default. False when nobody set either.</summary>
        private bool TryReadParameter(int index, KlangEventData data, int local, out float value)
        {
            value = 0f;
            if (local < 0) return false;
            int global = data.Parameters[local];
            ref KlangParameterRule rule = ref _parameters.Rules[global];
            if (!rule.IsShared && (_instances[index].ParameterMask & (1u << local)) != 0)
            {
                value = rule.Limit(_values[index * KlangEventData.MaxParameters + local]);
                return true;
            }

            value = _parameters.Shared(global);
            return _parameters.IsSet[global];
        }

        /// <summary>Everything that shapes one voice on this side: variance, node gains, and what the native engine does not do.</summary>
        private KlangVoiceMix Mix(int index, ref KlangVoiceSlot voice)
        {
            ref KlangInstance instance = ref _instances[index];
            float decibels = instance.GainDb + voice.LayerDb, semitones = instance.PitchSemitones, send = instance.ReverbSendDb, weight = 1f;
            var mix = new KlangVoiceMix { LowPass = 22000f, RampMs = 10f };
            KlangEventData? data = instance.Event;
            if (data != null)
            {
                for (int d = 0; d < voice.Path.Count; d++)
                {
                    ref KlangNodeData n = ref data.Nodes[voice.Path.Node[d]];
                    decibels += n.GainDb;
                    if (n.Kind == KlangNodeKind.Blend && !n.InEngine) weight *= BlendWeight(data, n, voice.Path.Child[d], ReadParameter(index, data, n.Parameter));
                }

                for (int i = 0; i < data.Curves.Length; i++)
                {
                    ref KlangCurveData curve = ref data.Curves[i];
                    if (curve.InEngine || (curve.Node >= 0 && voice.Path.Find(curve.Node) < 0)) continue;
                    float value = curve.Evaluate(ReadParameter(index, data, curve.Parameter));
                    mix.RampMs = Math.Max(mix.RampMs, curve.SmoothingMs);
                    switch (curve.Target)
                    {
                        case KlangRtpcCurve.Target.GainDb: decibels += value; break;
                        case KlangRtpcCurve.Target.PitchSemitones: semitones += value; break;
                        case KlangRtpcCurve.Target.LowPassHz: mix.LowPass = Math.Min(mix.LowPass, Math.Max(value, 20f)); break;
                        case KlangRtpcCurve.Target.HighPassHz: mix.HighPass = Math.Max(mix.HighPass, Math.Min(value, 20000f)); break;
                        case KlangRtpcCurve.Target.ReverbSendDb: send += value; break;
                        case KlangRtpcCurve.Target.NodeWeight: weight *= Mathf.Clamp01(value); break;
                    }
                }
            }

            if (data != null && data.HighPassInEngine) mix.HighPass = Math.Max(mix.HighPass, KlangEventRoutes.HighPassBaseHz);
            mix.Gain = Math.Min(4f, KlangMath.DbToGain(decibels) * weight);
            mix.Pitch = semitones == 0f ? 1f : Mathf.Clamp(MathF.Pow(2f, semitones / 12f), 0.125f, 8f);
            mix.Reverb = Math.Min(4f, KlangMath.DbToGain(send));
            return mix;
        }

        /// <summary>A crossfade between the two neighbours of <paramref name="x"/>; every other child is silent.</summary>
        private static float BlendWeight(KlangEventData data, in KlangNodeData n, int child, float x)
        {
            Span<KlangChildData> children = data.Children.AsSpan(n.FirstChild, n.ChildCount);
            float here = children[child].Position;
            if (x == here) return 1f;
            int other = x < here ? child - 1 : child + 1;
            if ((uint)other >= (uint)children.Length) return 1f; // past the first or last position
            float t = (x - here) / (children[other].Position - here);
            if (t >= 1f) return 0f;
            return n.Linear ? 1f - t : MathF.Cos(t * MathF.PI * 0.5f);
        }

        /// <summary>Sends what changed since the last frame, in as few calls as possible.</summary>
        private void Flush()
        {
            FlushMixer();
            FlushStems();
            _commandCount = _spatialCount = 0;
            // Backwards: an instance that ends moves the last one into its place, and that one is already done.
            for (int a = _activeCount - 1; a >= 0; a--)
            {
                int index = _active[a];
                ref KlangInstance instance = ref _instances[index];
                if (instance.Stopping) SendStops(index);
                if (instance.ScrapeDirty) SendScrape(index);
                if (instance.ParametersDirty) FlushParameters(index);
                if (instance.MotionDirty) QueueMotion(index);
                if (instance.AcousticsDirty) SendObstruction(index);
            }

            SendCommands();
            SendMotion();
        }

        private void SendScrape(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.ScrapeDirty = false;
            if (instance.FirstVoice < 0) return;
            NativeContinuousSynthParams synth = instance.Scrape;
            if (_api.SetContinuous(_engine, _voices[instance.FirstVoice].Id, &synth) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) instance.ScrapeDirty = true;
        }

        private void FlushParameters(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.ParametersDirty = false;
            KlangEventData? data = instance.Event;
            if (data != null && data.NativeParameters != 0u && instance.Native != 0UL) SendParameters(index, data);
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                ref KlangVoiceSlot voice = ref _voices[slot];
                if (voice.Fading) continue;
                if (data != null && voice.Leaf >= 0 && data.Nodes[voice.Leaf].Kind == KlangNodeKind.Continuous)
                {
                    NativeContinuousSynthParams synth = Synth(index, data, data.Nodes[voice.Leaf].Synth);
                    if (_api.SetContinuous(_engine, voice.Id, &synth) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) instance.ParametersDirty = true;
                }

                KlangVoiceMix mix = Mix(index, ref voice);
                uint changed = 0;
                if (Differs(mix.Gain, voice.Sent.Gain)) changed |= KlangAbi.KLANG_VOICE_PARAM_GAIN;
                if (Differs(mix.Pitch, voice.Sent.Pitch)) changed |= KlangAbi.KLANG_VOICE_PARAM_PITCH;
                if (Differs(mix.LowPass, voice.Sent.LowPass)) changed |= KlangAbi.KLANG_VOICE_PARAM_LOWPASS;
                if (Differs(mix.HighPass, voice.Sent.HighPass)) changed |= KlangAbi.KLANG_VOICE_PARAM_HIGHPASS;
                if (Differs(mix.Reverb, voice.Sent.Reverb)) changed |= KlangAbi.KLANG_VOICE_PARAM_REVERB_SEND;
                if (changed == 0) continue;
                voice.Sent = mix;
                if (_commandCount == KlangScratch.CommandCapacity) SendCommands();
                NativeVoiceCommand* command = &_scratch.Commands[_commandCount++];
                *command = Command(ref instance, index, mix);
                command->kind = KlangAbi.KLANG_VOICE_CMD_SET_PARAMS;
                command->flags = 0;
                command->user_data = HandleOf(index).Raw; // for Retry; the voice keeps its own
                command->voice = voice.Id;
                command->param_mask = changed;
                // Before the first block is out there is nothing to smooth from.
                command->ramp_ms = instance.StartedFrame == _frame ? 0f : mix.RampMs;
            }
        }

        private static bool Differs(float a, float b) => Math.Abs(a - b) > 1e-4f * Math.Max(Math.Abs(a), 1e-3f);

        private void SendCommands()
        {
            NativeVoiceCommand* next = _scratch.Commands;
            for (int left = _commandCount; left > 0;)
            {
                int status = _api.Submit(_engine, next, (uint)left, out uint accepted);
                if (status == KlangAbi.KLANG_STATUS_OK) break;
                next += accepted;
                left -= (int)accepted;
                if (left <= 0) break;
                if (status == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL)
                {
                    // Keep it for the next frame, with the value of that frame.
                    for (; left > 0; left--, next++) Retry(new KlangHandle(next->user_data), next->voice);
                    break;
                }

                next++; // a voice that ended meanwhile, or a refused value: skip that one
                left--;
            }

            _commandCount = 0;
        }

        private void Retry(KlangHandle owner, ulong voice)
        {
            if (Resolve(owner, out int index) != KlangError.None) return;
            _instances[index].ParametersDirty = true;
            for (int slot = _instances[index].FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                if (_voices[slot].Id == voice) _voices[slot].Sent = new KlangVoiceMix { Gain = -1f, Pitch = -1f, LowPass = -1f, HighPass = -1f, Reverb = -1f };
            }
        }

        private void QueueMotion(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.MotionDirty = false;
            if (instance.Event != null ? instance.Event.Spatial == KlangSpatialMode.Flat2D : instance.Kind == KlangInstanceKind.Stream && instance.StreamMode == KlangSpatialMode.Flat2D) return;
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                if (_spatialCount == KlangScratch.VoiceCapacity) SendMotion();
                _scratch.VoiceIds[_spatialCount] = _voices[slot].Id;
                Place(ref instance, instance.Event != null ? instance.Event.SpatialTemplate : ContactSpatial(ref instance), &_scratch.Spatial[_spatialCount++]);
            }
        }

        /// <summary>All emitters that moved, in one call.</summary>
        private void SendMotion()
        {
            if (_spatialCount == 0) return;
            if (_api.SetSpatial(_engine, _scratch.VoiceIds, _scratch.Spatial, (uint)_spatialCount) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL)
            {
                for (int a = 0; a < _activeCount; a++) _instances[_active[a]].MotionDirty |= _instances[_active[a]].HasPosition;
            }

            _spatialCount = 0;
        }
    }
}
