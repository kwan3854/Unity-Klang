#nullable enable
using System;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>Speed of a synth node whose event nobody gave a velocity: a firm hit.</summary>
        private const float DefaultSpeed = 2.5f;

        /// <summary>
        /// Starts a branch and returns how long it lasts in seconds, infinity for endless content. Problems end up in
        /// <paramref name="start"/>; a branch that cannot start does not stop its neighbours.
        /// </summary>
        private double StartNode(ref KlangStart start, int node, ref KlangVoicePath path)
        {
            KlangEventData data = _instances[start.Instance].Event!;
            KlangNodeData n = data.Nodes[node];
            int depth = path.Count;
            path.Push(node, 0);
            double seconds = 0d;
            switch (n.Kind)
            {
                case KlangNodeKind.Blend:
                    for (int i = 0; i < n.ChildCount; i++) seconds = Math.Max(seconds, StartChild(ref start, data, n, i, ref path));
                    break;
                case KlangNodeKind.Random:
                    if (n.ChildCount > 0) seconds = StartChild(ref start, data, n, PickRandom(ref _instances[start.Instance], data, n), ref path);
                    break;
                case KlangNodeKind.Shuffle:
                    if (n.ChildCount > 0) seconds = StartChild(ref start, data, n, PickShuffle(ref _instances[start.Instance], data, n), ref path);
                    break;
                case KlangNodeKind.Sequence when !n.Continuous:
                    if (n.ChildCount == 0) break;
                    int step = data.Nodes[node].Cursor % n.ChildCount;
                    data.Nodes[node].Cursor = step + 1;
                    seconds = StartChild(ref start, data, n, step, ref path);
                    break;
                case KlangNodeKind.Switch:
                    if (n.ChildCount > 0) seconds = StartChild(ref start, data, n, PickSwitch(start.Instance, data, n), ref path);
                    break;
                case KlangNodeKind.Sequence:
                case KlangNodeKind.Timeline:
                    seconds = StartProgram(ref start, data, n, node, ref path);
                    break;
                default:
                    seconds = StartVoice(ref start, data, node, ref path);
                    break;
            }

            path.Count = depth;
            return seconds;
        }

        private double StartChild(ref KlangStart start, KlangEventData data, in KlangNodeData parent, int child, ref KlangVoicePath path)
        {
            path.Child[path.Count - 1] = child;
            return StartNode(ref start, data.Children[parent.FirstChild + child].Node, ref path);
        }

        private static int PickRandom(ref KlangInstance instance, KlangEventData data, in KlangNodeData n)
        {
            Span<KlangChildData> children = data.Children.AsSpan(n.FirstChild, n.ChildCount);
            Span<int> history = data.History.AsSpan(n.FirstHistory, n.AvoidRepeats);
            // A fixed seed must give the same pick whatever was played before.
            if (instance.FixedSeed) history = default;
            if (!history.IsEmpty)
            {
                // Keep as much recent history as the enabled choices allow. Otherwise
                // zero-weight children would become the only candidates.
                int enabled = 0;
                for (int i = 0; i < children.Length; i++) if (children[i].Weight > 0f) enabled++;
                history = history.Slice(0, Math.Min(history.Length, Math.Max(0, enabled - 1)));
            }
            float total = 0f;
            for (int i = 0; i < children.Length; i++) if (history.IndexOf(i) < 0) total += children[i].Weight;
            int pick = -1;
            float at = KlangMath.NextFloat(ref instance.Rng) * total;
            for (int i = 0; i < children.Length; i++)
            {
                if (history.IndexOf(i) >= 0 || (total > 0f && children[i].Weight <= 0f)) continue;
                pick = i;
                if ((at -= children[i].Weight) < 0f) break;
            }

            if (history.Length > 0)
            {
                for (int i = history.Length - 1; i > 0; i--) history[i] = history[i - 1];
                history[0] = pick;
            }

            return Math.Max(0, pick);
        }

        private int PickShuffle(ref KlangInstance instance, KlangEventData data, in KlangNodeData n)
        {
            if (instance.FixedSeed)
            {
                // A fixed seed must give the same pick whatever was played before.
                KlangShuffleBag full = default;
                return KlangShuffle.Next(ref full, n.ChildCount, n.NoRepeat, KlangMath.Next(ref instance.Rng));
            }

            KlangShuffleData bag = data.Bags[n.Bag];
            ulong seed = _shuffleSeed + bag.Salt;
            if (bag.PerEmitter == null) return KlangShuffle.Next(ref bag.Shared, n.ChildCount, n.NoRepeat, seed);
            return KlangShuffle.Next(ref bag.PerEmitter.Get(instance.Emitter), n.ChildCount, n.NoRepeat, seed + KlangShuffle.SplitMix(instance.Emitter));
        }

        private int PickSwitch(int index, KlangEventData data, in KlangNodeData n)
        {
            if (n.Group < 0) return 0;
            ulong value = _switches[index * KlangEventData.MaxGroups + n.Group];
            if (value == 0UL && !_globalSwitches.TryGetValue(data.Groups[n.Group], out value)) return 0;
            for (int i = 0; i < n.ChildCount; i++) if (data.Children[n.FirstChild + i].SwitchValue == value) return i;
            return 0;
        }

        /// <summary>Starts a clip or synth node. Returns its length in seconds.</summary>
        private double StartVoice(ref KlangStart start, KlangEventData data, int node, ref KlangVoicePath path)
        {
            ref KlangInstance instance = ref _instances[start.Instance];
            KlangNodeData n = data.Nodes[node];
            KlangClipStore.Entry clip = default;
            if (n.Kind == KlangNodeKind.Sample)
            {
                if (n.Clip < 0) { start.Error = KlangError.AssetNotBaked; return 0d; }
                clip = _clips.Entries[n.Clip];
                if (clip.Id == 0UL) { start.Error = clip.Error; return 0d; }
            }

            int slot = TakeVoice(start.Instance);
            if (slot < 0) { start.Error = KlangError.VoiceLimitReached; return 0d; }
            ref KlangVoiceSlot voice = ref _voices[slot];
            voice.Leaf = node;
            voice.Path = path;
            voice.Sent = Mix(start.Instance, ref voice);

            NativeVoiceCommand command = Command(ref instance, start.Instance, voice.Sent, KlangEventRoutes.LayerOf(data, ref voice.Path));
            command.start_sample = start.At;
            command.stop_sample = start.Stop;
            command.quantize = start.Quantize;
            command.fade_in_ms = Math.Max(start.FadeInMs, n.FadeIn * 1000f);
            command.fade_out_ms = Math.Max(command.fade_out_ms, Math.Max(start.FadeOutMs, n.FadeOut * 1000f));
            if (start.CatchUp) command.flags |= KlangAbi.KLANG_VOICE_FLAG_CATCH_UP;
            if (!data.Virtualize) command.flags |= KlangAbi.KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE;
            NativeSpatialParams spatial;
            NativeSpatialParams* placed = null;
            if (data.Spatial != KlangSpatialMode.Flat2D)
            {
                command.flags |= KlangAbi.KLANG_VOICE_FLAG_SPATIAL;
                Place(ref instance, data.SpatialTemplate, &spatial);
                placed = &spatial;
            }

            int status;
            ulong id;
            double seconds;
            switch (n.Kind)
            {
                case KlangNodeKind.Sample:
                    command.source_kind = KlangAbi.KLANG_SOURCE_CLIP;
                    command.source = clip.Id;
                    command.loop_count = n.Loop ? -1 : 0;
                    if (!n.Loop && n.FadeOut > 0f && start.Stop == 0 && Has(KlangAbi.KLANG_CAP_CLIP_END_FADE))
                    {
                        command.flags |= KlangAbi.KLANG_VOICE_FLAG_FADE_AT_END;
                        command.fade_out_ms = n.FadeOut * 1000f;
                    }
                    float offset = clip.Seconds > 0f ? Mathf.Min(n.StartOffset, clip.Seconds * 0.999f) : 0f;
                    command.source_offset_frames = (ulong)(offset * clip.Rate);
                    seconds = n.Loop ? double.PositiveInfinity : (clip.Seconds - offset) / command.pitch;
                    status = _api.Play(_engine, &command, placed, out id);
                    break;
                case KlangNodeKind.Modal:
                    command.source_kind = KlangAbi.KLANG_SOURCE_MODAL;
                    command.source = data.Modals[n.Synth].Patch;
                    NativeModalTrigger trigger = Trigger(start.Instance, data, ref voice, data.Modals[n.Synth].Trigger);
                    seconds = 1d; // a guess for sequences; the voice itself rings as long as it needs
                    status = _api.PlayModal(_engine, &command, placed, &trigger, out id);
                    break;
                default:
                    command.source_kind = KlangAbi.KLANG_SOURCE_CONTINUOUS;
                    NativeContinuousSynthParams synth = Synth(start.Instance, data, n.Synth);
                    seconds = double.PositiveInfinity;
                    status = _api.PlayContinuous(_engine, &command, placed, &synth, out id);
                    break;
            }

            if (status != KlangAbi.KLANG_STATUS_OK)
            {
                FreeVoice(ref instance, slot, -1); // the newest voice is always the first of the list
                start.Error = KlangResult.MapNative(status);
                return 0d;
            }

            voice.Id = id;
            voice.Endless = double.IsInfinity(seconds);
            if (instance.HasObstruction) instance.AcousticsDirty = true;
            OnVoiceStarted(slot);
            start.Voices++;
            return seconds;
        }

        /// <summary>A PLAY command with everything that depends on the instance rather than on the source.</summary>
        private NativeVoiceCommand Command(ref KlangInstance instance, int index, in KlangVoiceMix mix, uint layer = 0u)
        {
            NativeVoiceCommand command = _command;
            command.kind = KlangAbi.KLANG_VOICE_CMD_PLAY;
            command.bus = (uint)instance.Bus;
            command.priority = instance.Priority;
            command.gain = mix.Gain;
            command.pitch = mix.Pitch;
            command.lowpass_hz = mix.LowPass;
            command.highpass_hz = mix.HighPass;
            command.reverb_send = mix.Reverb;
            command.user_data = HandleOf(index).Raw;
            if (instance.Paused) command.flags |= KlangAbi.KLANG_VOICE_FLAG_START_PAUSED;
            if (instance.Native != 0UL)
            {
                // Its events still carry the handle, and the priority is in the rules of the event.
                command.flags |= KlangAbi.KLANG_VOICE_FLAG_INSTANCE;
                command.user_data = KlangAbi.InstanceVoice(instance.Native, layer);
                command.priority = 128;
            }

            return command;
        }

        private static void Place(ref KlangInstance instance, in NativeSpatialParams template, NativeSpatialParams* spatial)
        {
            *spatial = template;
            if (instance.Forward.sqrMagnitude > 0f) Set(spatial->forward, instance.Forward);
            // An event with a 3D setup but no position plays in 2D until SetMotion gives it one.
            spatial->spatial_blend = instance.HasPosition ? 1f : 0f;
            spatial->position[0] = instance.Position.x; spatial->position[1] = instance.Position.y; spatial->position[2] = instance.Position.z;
            spatial->velocity[0] = instance.Velocity.x; spatial->velocity[1] = instance.Velocity.y; spatial->velocity[2] = instance.Velocity.z;
        }

        private NativeModalTrigger Trigger(int index, KlangEventData data, ref KlangVoiceSlot voice, NativeModalTrigger trigger)
        {
            trigger.velocity_mps = TryReadParameter(index, data, data.Velocity, out float speed) ? Mathf.Clamp(speed, 0f, 60f) : DefaultSpeed;
            if (TryReadParameter(index, data, data.Mass, out float mass) && mass > 0f) trigger.mass_kg = mass;
            if (TryReadParameter(index, data, data.Wetness, out float wetness)) trigger.wetness = Mathf.Clamp01(wetness);
            for (int i = 0; i < data.Curves.Length; i++)
            {
                ref KlangCurveData curve = ref data.Curves[i];
                if (curve.Node >= 0 && voice.Path.Find(curve.Node) < 0) continue;
                if (curve.Target == Authoring.KlangRtpcCurve.Target.SynthBrightness) trigger.brightness *= Mathf.Max(0.05f, curve.Evaluate(ReadParameter(index, data, curve.Parameter)));
                else if (curve.Target == Authoring.KlangRtpcCurve.Target.SynthDamping) trigger.damping_scale *= Mathf.Max(0.05f, curve.Evaluate(ReadParameter(index, data, curve.Parameter)));
            }

            trigger.seed = KlangMath.Next(ref _instances[index].Rng);
            return trigger;
        }

        private NativeContinuousSynthParams Synth(int index, KlangEventData data, int synth)
        {
            NativeContinuousSynthParams values = data.Continuous[synth];
            if (TryReadParameter(index, data, data.Velocity, out float speed)) values.slide_speed_mps = Mathf.Max(0f, speed);
            if (TryReadParameter(index, data, data.Mass, out float mass)) values.normal_force_n = Mathf.Max(0f, mass) * 9.81f;
            if (TryReadParameter(index, data, data.Tension, out float tension)) values.tension = Mathf.Clamp01(tension);
            return values;
        }
    }
}
