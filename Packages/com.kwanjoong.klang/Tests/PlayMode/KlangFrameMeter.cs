#nullable enable
using System;
using System.Diagnostics;
using System.Threading;
using UnityEngine.LowLevel;
using UnityEngine.Profiling;

#pragma warning disable CS0618 // Unity 7 prefers ProfilerRecorder, which has no count of samples for a stretch of code

namespace Klang.Tests
{
    /// <summary>
    /// Counts the managed allocations and the time of Klang's profiler markers in each pass of the player loop, on the main
    /// thread. It switches the recorders itself, first and last in the loop: "GC Allocated In Frame" is always 0 in batch
    /// mode, where Unity never closes a profiler frame. What the Editor does between two passes does not count.
    /// It also keeps the pace: batch mode ignores Application.targetFrameRate and would run far ahead of the audio.
    /// </summary>
    internal sealed class KlangFrameMeter : IDisposable
    {
        private struct Begin { }
        private struct End { }

        /// <summary>One sum per marker: every main-thread entry of Klang except the calls a game makes itself.</summary>
        internal static readonly string[] Markers = { "Klang.Engine", "Klang.Motion", "Klang.Listener", "Klang.Contact", "Klang.Footstep", "Klang.Voice", "Klang.Scanner" };

        internal readonly int[] Allocations;
        internal readonly float[][] Micros;
        private readonly Recorder _allocations;
        private readonly Recorder[] _markers;
        private readonly PlayerLoopSystem _original;
        private readonly long _period;
        private long _due;
        private int _skip;

        internal int Frames { get; private set; }
        internal bool Done => Frames >= Allocations.Length;
        internal bool IsValid => _allocations.isValid;

        internal KlangFrameMeter(int warmup, int frames, int frameRate)
        {
            _period = Stopwatch.Frequency / frameRate;
            _due = Stopwatch.GetTimestamp();
            Allocations = new int[frames];
            Micros = new float[Markers.Length][];
            _markers = new Recorder[Markers.Length];
            for (int i = 0; i < Markers.Length; i++)
            {
                Micros[i] = new float[frames];
                _markers[i] = Recorder.Get(Markers[i]);
                _markers[i].FilterToCurrentThread();
                _markers[i].enabled = false;
            }

            _allocations = Recorder.Get("GC.Alloc");
            _allocations.FilterToCurrentThread();
            _allocations.enabled = false;
            _skip = warmup;
            _original = PlayerLoop.GetCurrentPlayerLoop();
            PlayerLoopSystem loop = _original;
            var systems = new PlayerLoopSystem[_original.subSystemList.Length + 2];
            _original.subSystemList.CopyTo(systems, 1);
            systems[0] = new PlayerLoopSystem { type = typeof(Begin), updateDelegate = OnBegin };
            systems[systems.Length - 1] = new PlayerLoopSystem { type = typeof(End), updateDelegate = OnEnd };
            loop.subSystemList = systems;
            PlayerLoop.SetPlayerLoop(loop);
        }

        private void OnBegin()
        {
            if (Done) return;
            for (int i = 0; i < _markers.Length; i++) _markers[i].enabled = true;
            _allocations.enabled = true;
        }

        private void OnEnd()
        {
            if (!_allocations.enabled) return;
            _allocations.enabled = false;
            for (int i = 0; i < _markers.Length; i++) _markers[i].enabled = false;
            if (_skip > 0) { _skip--; Pace(); return; }
            Allocations[Frames] = _allocations.sampleBlockCount;
            for (int i = 0; i < _markers.Length; i++) Micros[i][Frames] = _markers[i].elapsedNanoseconds * 0.001f;
            Frames++;
            Pace();
        }

        private void Pace()
        {
            long now = Stopwatch.GetTimestamp();
            _due = Math.Max(_due + _period, now - _period); // after a hitch, go on from here
            while ((now = Stopwatch.GetTimestamp()) < _due) Thread.Sleep(_due - now > Stopwatch.Frequency / 500 ? 1 : 0);
        }

        public void Dispose() => PlayerLoop.SetPlayerLoop(_original);
    }
}
