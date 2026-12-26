#nullable enable
using System;
using System.Reflection;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Makes the preview audible. It keeps a one-second looping clip about 90 ms ahead of the play position, from the main
    /// thread. No audio callback is involved, so the audio thread stays detached from the scripting runtime (SPEC_03, D2).
    /// Without a device, or in tests, the engine simply advances with the clock and the meters still move.
    /// </summary>
    internal sealed class PreviewOutput : IDisposable
    {
        private const int RingFrames = 48000, LeadFrames = 4352;

        // Unity has no public way to play a clip in Edit Mode without a scene object. If these internals ever go away,
        // the preview turns silent, says so in the status bar, and everything else keeps working.
        private static readonly Type? AudioUtil = typeof(UnityEditor.EditorWindow).Assembly.GetType("UnityEditor.AudioUtil");
        private static readonly MethodInfo? PlayClip = Method("PlayPreviewClip", 3), StopClips = Method("StopAllPreviewClips", 0),
            PositionOf = Method("GetPreviewClipSamplePosition", 0), IsPlaying = Method("IsPreviewClipPlaying", 0);

        private static MethodInfo? Method(string name, int parameters)
        {
            if (AudioUtil == null) return null;
            foreach (MethodInfo method in AudioUtil.GetMethods(BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic))
                if (method.Name == name && method.GetParameters().Length == parameters) return method;
            return null;
        }

        private readonly PreviewEngine _engine;
        private readonly float[] _block = new float[PreviewEngine.BlockFrames * 2], _silence = new float[8192 * 2];
        private AudioClip? _ring;
        private int _write;
        private double _lastTime = -1, _owed;
        private bool _running;

        public PreviewOutput(PreviewEngine engine, bool silent) { _engine = engine; Silent = silent || PlayClip == null || StopClips == null || PositionOf == null || IsPlaying == null; }

        /// <summary>True when nothing reaches the speakers: tests, batch mode, or missing Editor internals.</summary>
        public bool Silent { get; private set; }

        /// <summary>Call often. <paramref name="now"/> is a clock in seconds.</summary>
        public void Pump(double now)
        {
            double elapsed = _lastTime < 0 ? 0 : Math.Min(0.5, Math.Max(0, now - _lastTime));
            _lastTime = now;
            if (Silent) { Advance(elapsed); return; }
            try
            {
                if (!_running) { if (_engine.IsAudible || _engine.HasWork) Start(); return; }
                if (!_engine.IsAudible && !_engine.HasWork) { Stop(); return; }
                if (!(bool)IsPlaying!.Invoke(null, null)!) { _running = false; return; } // Another tool took the preview channel.
                Fill();
            }
            catch (TargetInvocationException e)
            {
                Debug.LogWarning("Klang Studio: audition output is unavailable: " + e.InnerException?.Message);
                Silent = true;
            }
        }

        private void Advance(double elapsed)
        {
            _owed += elapsed * _engine.SampleRate;
            while (_owed >= PreviewEngine.BlockFrames) { _engine.RenderBlock(_block, 0); _owed -= PreviewEngine.BlockFrames; }
        }

        private void Start()
        {
            if (_ring == null)
            {
                _ring = AudioClip.Create("Klang Studio audition", RingFrames, 2, _engine.SampleRate, false);
                _ring.hideFlags = HideFlags.HideAndDontSave;
            }
            _ring.SetData(new float[RingFrames * 2], 0);
            _write = 0;
            while (_write < LeadFrames) WriteBlock();
            StopClips!.Invoke(null, null);
            PlayClip!.Invoke(null, new object[] { _ring, 0, true });
            _running = true;
        }

        private void Fill()
        {
            int play = (int)PositionOf!.Invoke(null, null)!, ahead = (_write - play + RingFrames) % RingFrames;
            if (ahead > RingFrames / 2)
            {
                // The Editor stalled for longer than the lead, and the device has been playing silence.
                _engine.Underruns++;
                _write = play / PreviewEngine.BlockFrames * PreviewEngine.BlockFrames + PreviewEngine.BlockFrames * 2;
                _write %= RingFrames;
                ahead = PreviewEngine.BlockFrames;
            }
            for (; ahead < LeadFrames; ahead += PreviewEngine.BlockFrames) WriteBlock();
            // Old audio ahead of the write position must not be heard if the Editor stalls now.
            Write(_silence, _write);
        }

        private void WriteBlock()
        {
            _engine.RenderBlock(_block, 0);
            Write(_block, _write);
            _write = (_write + PreviewEngine.BlockFrames) % RingFrames;
        }

        private void Write(float[] stereo, int at)
        {
            // SetData wraps around the end of the clip by itself.
            _ring!.SetData(stereo, at);
        }

        private void Stop()
        {
            if (_running && IsPlaying != null && (bool)IsPlaying.Invoke(null, null)!) StopClips!.Invoke(null, null);
            _running = false;
        }

        public void Dispose()
        {
            if (!Silent) Stop();
            if (_ring != null) UnityEngine.Object.DestroyImmediate(_ring);
        }
    }
}
