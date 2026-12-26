#nullable enable
using System;
using System.Globalization;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Bars and beats of a segment, with a flag on every bar where a NextMarker change may leave.</summary>
    internal sealed class BarRuler : StudioCanvas
    {
        private KlangMusicTrackSO? _track;
        private KlangMusicTrackSO.Segment? _segment;
        public BarRuler() { AddToClassList("klang-ruler"); tooltip = "Bars and beats. A flag marks a bar where a 'next marker' change may leave"; }
        public void Show(KlangMusicTrackSO? track, KlangMusicTrackSO.Segment? segment) { _track = track; _segment = segment; MarkDirtyRepaint(); }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            if (_track == null || _segment == null) return;
            Painter2D p = context.painter2D;
            int bars = Mathf.Max(1, _segment.bars), beats = Mathf.Max(1, _track.beatsPerBar), every = Mathf.Max(1, Mathf.CeilToInt(24f / (area.width / bars)));
            for (int bar = 0; bar < bars; bar++)
            {
                float x = area.xMin + area.width * bar / bars, width = area.width / bars;
                p.Line(new Vector2(x, area.yMin + 6f), new Vector2(x, area.yMax), Palette.Faint);
                if (bar % every == 0) context.DrawText((bar + 1).ToString(CultureInfo.InvariantCulture), new Vector2(x + 4f, area.yMin + 5f), 11f, Palette.Text);
                if (width / beats > 7f) for (int beat = 1; beat < beats; beat++) p.Line(new Vector2(x + width * beat / beats, area.yMax - 6f), new Vector2(x + width * beat / beats, area.yMax), Palette.Faint);
            }
            foreach (int exit in _segment.exitBars)
            {
                if (exit < 1 || exit > bars) continue;
                float x = area.xMin + area.width * exit / bars;
                bool last = exit == bars;
                p.fillColor = Palette.Warm;
                p.BeginPath(); p.MoveTo(new Vector2(x, area.yMin + 3f)); p.LineTo(new Vector2(last ? x - 9f : x + 9f, area.yMin + 7f)); p.LineTo(new Vector2(x, area.yMin + 11f)); p.ClosePath(); p.Fill();
                p.Line(new Vector2(x, area.yMin + 3f), new Vector2(x, area.yMax), Palette.Warm, 1.5f);
            }
        }
    }

    /// <summary>One stem of one segment on the bar grid. The clip is drawn at its real length, so a gap at the loop is visible.</summary>
    internal sealed class StemClip : StudioCanvas
    {
        private KlangMusicTrackSO? _track;
        private KlangMusicTrackSO.Segment? _segment;
        private AudioClip? _clip;
        private bool _audible = true;
        private readonly Label _warning = Ui.Text("", "klang-lane__warning");

        public StemClip() { AddToClassList("klang-lane__clip"); Add(_warning); }

        public string Warning => _warning.IsShown() ? _warning.text : "";
        public bool Audible { set { if (_audible == value) return; _audible = value; MarkDirtyRepaint(); } }

        public void Show(KlangMusicTrackSO track, KlangMusicTrackSO.Segment segment, AudioClip? clip)
        {
            _track = track; _segment = segment; _clip = clip;
            long error = clip != null ? MusicMath.LengthError(track, segment, clip) : 0;
            _warning.Show(error != 0);
            _warning.text = Math.Abs(error) + " samples too " + (error < 0 ? "short" : "long");
            _warning.tooltip = segment.loop ? "The clip does not fill its bars exactly, so it clicks or drifts at the loop." : "The clip does not end on a bar line.";
            tooltip = clip != null ? clip.name + ", drop another clip to replace it" : "Drop a clip here";
            MarkDirtyRepaint();
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            if (_track == null || _segment == null) return;
            Painter2D p = context.painter2D;
            int bars = Mathf.Max(1, _segment.bars);
            for (int bar = 0; bar <= bars; bar++) p.Line(new Vector2(area.xMin + area.width * bar / bars, area.yMin), new Vector2(area.xMin + area.width * bar / bars, area.yMax), Palette.Grid);
            if (_clip == null) { context.DrawText("Drop a clip here", new Vector2(area.xMin + 10f, area.center.y - 7f), 11f, StudioPalette.Fade(Palette.Text, 0.55f)); return; }
            float share = Mathf.Clamp01(_clip.length / (float)MusicMath.SegmentSeconds(_track, _segment));
            var body = new Rect(area.xMin + 1f, area.yMin + 4f, area.width * share - 2f, area.height - 8f);
            Color color = _audible ? Palette.Accent : Palette.Virtual;
            p.FillRect(body, StudioPalette.Fade(color, 0.13f), 3f);
            PreviewClip data = PreviewClip.Of(_clip);
            if (data.Unreadable) p.Dashed(new Vector2(body.xMin + 4f, body.center.y), new Vector2(body.xMax - 4f, body.center.y), Palette.Virtual);
            else NodeVisual.DrawPeaks(p, body, data.Peaks, color);
        }
    }

    /// <summary>One dot per beat of the bar. The first is larger, the current one is filled.</summary>
    internal sealed class BeatDots : StudioCanvas
    {
        private int _beats = 4, _current = -1;
        private float _phase;
        public BeatDots() { AddToClassList("klang-music__beats"); tooltip = "The beat of the bar"; }

        public void Show(int beats, int current, float phase)
        {
            if (_beats == beats && _current == current && Mathf.Abs(phase - _phase) < 0.04f) return;
            _beats = beats; _current = current; _phase = phase;
            MarkDirtyRepaint();
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            float step = Mathf.Min(26f, area.width / _beats);
            for (int i = 0; i < _beats; i++)
            {
                var at = new Vector2(area.xMin + step * (i + 0.5f), area.center.y);
                float radius = Mathf.Min(step * 0.36f, i == 0 ? 7f : 5f);
                if (i == _current) context.painter2D.Dot(at, radius * (1.25f - 0.25f * _phase), Palette.Accent);
                else context.painter2D.Ring(at, radius, Palette.Faint);
            }
        }
    }
}
