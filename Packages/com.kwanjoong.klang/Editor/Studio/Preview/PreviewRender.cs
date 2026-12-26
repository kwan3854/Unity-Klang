#nullable enable
using System;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// A sound rendered offline by a private preview engine: the picture and the figures next to a play button. The same
    /// settings always give the same result.
    /// </summary>
    internal sealed class PreviewRender
    {
        public readonly float[] Mono;
        /// <summary>Linear peak after the limiter.</summary>
        public float Peak { get; private set; }
        /// <summary>Time of the last sample above -60 dBFS.</summary>
        public float Seconds { get; private set; }
        public float Lufs { get; private set; } = PreviewMath.SilenceDb;
        /// <summary>Still sounding when the render ended.</summary>
        public bool IsCut { get; private set; }
        public Vector2[] Peaks { get; }

        public PreviewRender(Action<PreviewEngine> start, float maxSeconds = 1f)
        {
            using var engine = new PreviewEngine();
            start(engine);
            int blocks = (int)(maxSeconds * engine.SampleRate / PreviewEngine.BlockFrames), last = 0;
            var stereo = new float[PreviewEngine.BlockFrames * 2];
            Mono = new float[blocks * PreviewEngine.BlockFrames];
            for (int b = 0, at = 0; b < blocks; b++)
            {
                engine.RenderBlock(stereo, 0);
                for (int i = 0; i < PreviewEngine.BlockFrames; i++, at++)
                {
                    float sample = (stereo[i * 2] + stereo[i * 2 + 1]) * 0.5f, level = Mathf.Abs(sample);
                    Mono[at] = sample;
                    if (level > 0.001f) last = at;
                    Peak = Mathf.Max(Peak, level);
                }
                if (engine.TryReadMeter(KlangBusKind.Master, out KlangBusMeter meter)) Lufs = Mathf.Max(Lufs, meter.LufsMomentary);
            }
            Seconds = last / (float)engine.SampleRate;
            IsCut = last > Mono.Length - engine.SampleRate / 50;
            Peaks = PreviewClip.PeaksOf(Mono, Mono.Length, 256);
        }

        public string Summary => PreviewMath.ToDb(Peak).ToString("0.0", System.Globalization.CultureInfo.InvariantCulture) + " dBFS, " + (IsCut ? "over " + Mathf.Round(Seconds) + " s" : Units.Seconds(Seconds));
    }

    /// <summary>The waveform of an offline render.</summary>
    internal sealed class RenderScope : StudioCanvas
    {
        private Vector2[]? _peaks;
        public RenderScope(string tip) { tooltip = tip; AddToClassList("klang-scope"); }
        public Vector2[]? Peaks { set { _peaks = value; MarkDirtyRepaint(); } }

        protected override void Draw(UnityEngine.UIElements.MeshGenerationContext context, Rect area)
        {
            if (_peaks != null) NodeVisual.DrawPeaks(context.painter2D, area, _peaks, Palette.Accent);
        }
    }
}
