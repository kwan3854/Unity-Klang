#nullable enable
using System;
using System.Collections.Generic;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>How far ahead sounds are queued. They start on their exact sample even if the game stalls for less than this.</summary>
        private const double LookaheadSeconds = 0.25d;
        private readonly Dictionary<ulong, ulong> _globalSwitches = new Dictionary<ulong, ulong>(32);

        private double StartProgram(ref KlangStart start, KlangEventData data, in KlangNodeData n, int node, ref KlangVoicePath path)
        {
            if (n.ChildCount == 0) return 0d;
            int slot = TakeProgram(start.Instance);
            if (slot < 0) { start.Error = KlangError.CapacityExceeded; return 0d; }
            ref KlangProgram program = ref _programs[slot];
            program.Node = node;
            program.Path = path;
            program.Origin = start.At != 0UL ? start.At : ProgramOrigin(start.Quantize);
            bool timeline = n.Kind == KlangNodeKind.Timeline;
            double seconds = timeline && !IsLooping(n) ? TimelineSeconds(data, n) : double.PositiveInfinity;
            AdvanceProgram(slot, ref start);
            return seconds;
        }

        private static bool IsLooping(in KlangNodeData n) => n.LoopEnd > n.LoopStart + 0.01f;

        private static double TimelineSeconds(KlangEventData data, in KlangNodeData n)
        {
            double end = 0d;
            for (int i = 0; i < n.ChildCount; i++) end = Math.Max(end, data.Children[n.FirstChild + i].Start + data.Children[n.FirstChild + i].Duration);
            return end;
        }

        /// <summary>The sample a program counts from. A block of margin keeps its first sound from starting late.</summary>
        private ulong ProgramOrigin(uint quantize)
        {
            _api.SampleClock(_engine, out _clock);
            ulong soon = _clock + (ulong)Math.Max(_blockFrames, (int)KlangAbi.KLANG_QUANTUM_FRAMES);
            if (quantize == KlangAbi.KLANG_QUANTIZE_IMMEDIATE) return soon;
            NativeMusicPosition music;
            if (_api.MusicPosition(_engine, &music) != KlangAbi.KLANG_STATUS_OK || music.running == 0) return soon;
            return Math.Max(soon, quantize == KlangAbi.KLANG_QUANTIZE_NEXT_BEAT ? music.next_beat_sample : music.next_bar_sample);
        }

        private void AdvancePrograms()
        {
            for (int a = _activeCount - 1; a >= 0; a--)
            {
                int index = _active[a];
                ref KlangInstance instance = ref _instances[index];
                if (instance.FirstProgram < 0 || instance.Paused) continue;
                var start = new KlangStart { Instance = index };
                for (int slot = instance.FirstProgram; slot >= 0;)
                {
                    int next = _programs[slot].Next; // the program may end below
                    AdvanceProgram(slot, ref start);
                    slot = next;
                }

                if (start.Error != KlangError.Uninitialized) KlangLog.Failure(start.Error, "a timeline or sequence step");
                ReleaseIfDone(index);
            }
        }

        /// <summary>Queues every child that is due within the look-ahead, and ends the program after its last one.</summary>
        private void AdvanceProgram(int slot, ref KlangStart start)
        {
            KlangProgram program = _programs[slot];
            KlangEventData data = _instances[program.Instance].Event!;
            KlangNodeData n = data.Nodes[program.Node];
            int depth = program.Path.Count;
            ulong horizon = _clock + (ulong)(LookaheadSeconds * _sampleRate);
            var child = new KlangStart { Instance = program.Instance, CatchUp = true };
            bool timeline = n.Kind == KlangNodeKind.Timeline, done = false;
            double loop = n.LoopEnd - n.LoopStart;
            for (int guard = 0; guard < 64 && !done; guard++)
            {
                if (program.NextChild >= n.ChildCount || (timeline && IsLooping(n) && data.Children[n.FirstChild + program.NextChild].Start >= n.LoopEnd))
                {
                    int first = timeline && IsLooping(n) ? FirstInLoop(data, n) : -1;
                    done = first < 0;
                    program.NextChild = first;
                    program.Loops++;
                    continue;
                }

                KlangChildData next = data.Children[n.FirstChild + program.NextChild];
                child.At = timeline ? program.Origin + (ulong)((next.Start + program.Loops * loop) * _sampleRate) : program.Origin;
                if (child.At > horizon) break;
                child.Stop = 0UL;
                child.FadeInMs = next.FadeIn * 1000f;
                child.FadeOutMs = next.FadeOut * 1000f;
                if (timeline)
                {
                    double end = next.Duration > 0f ? next.Start + next.Duration : double.PositiveInfinity;
                    if (IsLooping(n) && next.Start >= n.LoopStart) end = Math.Min(end, n.LoopEnd);
                    // The fade ends where the clip ends.
                    if (!double.IsInfinity(end)) child.Stop = child.At + (ulong)(Math.Max(end - next.Start - next.FadeOut, 0.001d) * _sampleRate);
                }

                double seconds = StartChild(ref child, data, n, program.NextChild, ref program.Path);
                program.Path.Count = depth;
                program.NextChild++;
                if (timeline) continue;
                if (double.IsInfinity(seconds)) done = true; // an endless step is the last one
                else program.Origin += (ulong)(seconds * _sampleRate);
            }

            start.Voices += child.Voices;
            if (child.Error != KlangError.Uninitialized) start.Error = child.Error;
            if (done) FreeProgram(slot);
            else
            {
                program.Next = _programs[slot].Next; // a nested program may have been taken meanwhile
                _programs[slot] = program;
            }
        }

        private static int FirstInLoop(KlangEventData data, in KlangNodeData n)
        {
            for (int i = 0; i < n.ChildCount; i++)
            {
                float start = data.Children[n.FirstChild + i].Start;
                if (start >= n.LoopStart && start < n.LoopEnd) return i;
            }

            return -1;
        }

        /// <summary>
        /// Chooses a branch. Endless sounds crossfade to it at once; one-shots only while nobody can have heard them, so
        /// play paused, set the switch, then resume. <see cref="SetGlobalSwitch"/> decides before the sound starts.
        /// </summary>
        public KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!group.IsValid || !value.IsValid) return KlangError.InvalidId;
            KlangEventData? data = _instances[index].Event;
            int local = data != null ? Array.IndexOf(data.Groups, group.Value) : -1;
            if (local < 0) return KlangError.UnknownParameter;
            ref ulong current = ref _switches[index * KlangEventData.MaxGroups + local];
            if (current == value.Value) return KlangResult.Ok;
            current = value.Value;
            return ReplaceBranches(index, local);
        }

        /// <summary>The value for every sound without its own, from the next start on.</summary>
        public KlangResult SetGlobalSwitch(KlangId group, KlangId value)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!group.IsValid || !value.IsValid) return KlangError.InvalidId;
            if (_globalSwitches.Count >= 32 && !_globalSwitches.ContainsKey(group.Value)) return KlangError.CapacityExceeded; // never grows
            _globalSwitches[group.Value] = value.Value;
            return KlangResult.Ok;
        }

        private KlangResult ReplaceBranches(int index, int group)
        {
            ref KlangInstance instance = ref _instances[index];
            KlangEventData data = instance.Event!;
            if (instance.Stopping) return KlangResult.Ok;
            bool unheard = instance.Paused && instance.PausedAt == _clock || instance.StartedFrame == _frame;
            KlangError error = KlangError.None;
            for (int slot = instance.FirstVoice; slot >= 0;)
            {
                KlangVoicePath path = _voices[slot].Path;
                int next = _voices[slot].Next, at = -1, choice = 0;
                if (!_voices[slot].Fading && (unheard || _voices[slot].Endless))
                {
                    for (int d = 0; d < path.Count && at < 0; d++)
                    {
                        ref KlangNodeData n = ref data.Nodes[path.Node[d]];
                        if (n.Kind != KlangNodeKind.Switch || n.Group != group) continue;
                        choice = PickSwitch(index, data, n);
                        if (choice != path.Child[d]) at = d;
                    }
                }

                if (at < 0) { slot = next; continue; }
                int node = path.Node[at], old = path.Child[at];
                float fade = unheard ? 0f : data.Nodes[node].Crossfade * 1000f;
                // Everything below the old branch leaves together; the new branch starts once.
                for (int s = instance.FirstVoice; s >= 0; s = _voices[s].Next)
                {
                    int d = _voices[s].Fading ? -1 : _voices[s].Path.Find(node);
                    if (d >= 0 && _voices[s].Path.Child[d] == old) _voices[s].Fading = StopVoice(_voices[s].Id, fade);
                }

                var start = new KlangStart { Instance = index, FadeInMs = fade };
                path.Count = at + 1;
                StartChild(ref start, data, data.Nodes[node], choice, ref path);
                if (start.Error != KlangError.Uninitialized) error = start.Error;
                slot = instance.FirstVoice; // the list changed; voices that fade are skipped now
            }

            return error == KlangError.None ? KlangResult.Ok : error;
        }
    }
}
