#nullable enable
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// How a meter moves: it rises at once, falls 20 dB per second, holds the highest peak for 1.5 s and latches a clip
    /// until someone clicks it. It depends on time only, not on the redraw rate.
    /// </summary>
    internal struct MeterBallistics
    {
        public const float FallPerSecond = 20f, HoldSeconds = 1.5f, ClipDb = -0.05f;
        private bool _started;
        private double _last, _heldSince;
        private float _peak, _rms, _hold;

        public readonly float PeakDb => _started ? _peak : PreviewMath.SilenceDb;
        public readonly float RmsDb => _started ? _rms : PreviewMath.SilenceDb;
        public readonly float HoldDb => _started ? _hold : PreviewMath.SilenceDb;
        public bool Clipped { get; private set; }
        public readonly bool IsSilent => !_started || _peak <= -90f && _hold <= -90f;

        public void Feed(float peak, float rms, double now)
        {
            float peakDb = PreviewMath.ToDb(float.IsNaN(peak) ? 0f : peak), rmsDb = PreviewMath.ToDb(float.IsNaN(rms) ? 0f : rms);
            float fall = _started ? FallPerSecond * Mathf.Max(0f, (float)(now - _last)) : 0f;
            _peak = _started ? Mathf.Max(peakDb, _peak - fall) : peakDb;
            _rms = _started ? Mathf.Max(rmsDb, _rms - fall) : rmsDb;
            if (!_started || peakDb >= _hold) { _hold = peakDb; _heldSince = now; }
            else if (now - _heldSince > HoldSeconds) _hold = Mathf.Max(peakDb, _hold - fall);
            if (peakDb >= ClipDb) Clipped = true;
            _last = now; _started = true;
        }

        public void ResetClip() => Clipped = false;
    }
}
