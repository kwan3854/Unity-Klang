#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>The picture in a layer row: waveform, modes, blend regions, weights, steps or clips. It is what tells two layers apart.</summary>
    internal sealed class NodeVisual : StudioCanvas
    {
        private readonly KlangEventSO _asset;
        private readonly KlangNode _node;
        private float _live = float.NaN;

        public NodeVisual(KlangEventSO asset, KlangNode node) { _asset = asset; _node = node; pickingMode = PickingMode.Ignore; AddToClassList("klang-node__visual"); }

        /// <summary>The parameter a blend follows, for the live marker.</summary>
        public string? Parameter => _node is KlangBlendNode { positions: { Count: > 0 } } blend ? blend.parameter : null;
        public float Live { set { if (_live.Equals(value)) return; _live = value; MarkDirtyRepaint(); } }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            Painter2D p = context.painter2D;
            switch (_node)
            {
                case KlangSampleNode sample when sample.clip != null: DrawPeaks(p, area, PreviewClip.Of(sample.clip), Palette); break;
                case KlangSampleNode _: context.DrawText("Drop a clip", new Vector2(area.xMin + 6f, area.center.y - 6f), 10f, Palette.Virtual); break;
                case KlangModalSynthNode modal: DrawModes(p, area, PreviewMaterial.ModesOrDefault(modal.modes, modal.target), modal.sizeScale, Palette); break;
                case KlangContinuousSynthNode synth: DrawTexture(p, area, synth); break;
                case KlangBlendNode blend: DrawBlend(p, area, blend); break;
                case KlangRandomNode random: DrawWeights(p, area, random); break;
                case KlangShuffleNode shuffle: DrawCards(p, area, shuffle); break;
                case KlangSequenceNode sequence: DrawSteps(p, area, sequence.children.Count); break;
                case KlangSwitchNode choice: DrawSteps(p, area, choice.children.Count, choice.values, context); break;
                case KlangTimelineNode timeline: DrawClips(p, area, timeline); break;
            }
        }

        public static void DrawPeaks(Painter2D p, Rect area, PreviewClip clip, in StudioPalette palette)
        {
            if (clip.Unreadable) p.Dashed(new Vector2(area.xMin + 4f, area.center.y), new Vector2(area.xMax - 4f, area.center.y), palette.Virtual);
            else DrawPeaks(p, area, clip.Peaks, palette.Accent);
        }

        /// <summary>One filled outline, normalized to the loudest column.</summary>
        public static void DrawPeaks(Painter2D p, Rect area, Vector2[] peaks, Color color)
        {
            float loudest = 1e-4f;
            foreach (Vector2 v in peaks) loudest = Mathf.Max(loudest, Mathf.Max(v.y, -v.x));
            int columns = Mathf.Clamp((int)(area.width / 1.5f), 2, peaks.Length);
            float scale = (area.height * 0.5f - 2f) / loudest, step = area.width / (columns - 1), mid = area.center.y;
            p.fillColor = color;
            p.BeginPath();
            for (int i = 0; i < columns; i++)
            {
                var point = new Vector2(area.xMin + i * step, mid - Mathf.Max(0.5f, Extreme(peaks, i, columns, true) * scale));
                if (i == 0) p.MoveTo(point); else p.LineTo(point);
            }
            for (int i = columns - 1; i >= 0; i--) p.LineTo(new Vector2(area.xMin + i * step, mid - Mathf.Min(-0.5f, Extreme(peaks, i, columns, false) * scale)));
            p.ClosePath();
            p.Fill();
        }

        private static float Extreme(Vector2[] peaks, int column, int columns, bool high)
        {
            float value = 0f;
            for (int i = column * peaks.Length / columns; i < Mathf.Max(column * peaks.Length / columns + 1, (column + 1) * peaks.Length / columns) && i < peaks.Length; i++)
                value = high ? Mathf.Max(value, peaks[i].y) : Mathf.Min(value, peaks[i].x);
            return value;
        }

        /// <summary>Each mode is a stem at its pitch (log scale, 50 Hz to 12 kHz): height is loudness, the tail to the right is ring time.</summary>
        public static void DrawModes(Painter2D p, Rect area, IReadOnlyList<KlangModalSynthNode.Mode> modes, float sizeScale, in StudioPalette palette)
        {
            float bottom = area.yMax - 2f, height = area.height - 6f;
            foreach (KlangModalSynthNode.Mode mode in modes)
            {
                float x = area.xMin + 5f + (area.width - 10f) * Mathf.Clamp01(Mathf.Log(Mathf.Max(50f, mode.frequencyHz / Mathf.Max(0.1f, sizeScale)) / 50f) / Mathf.Log(240f));
                float h = Mathf.Clamp01(mode.relativeGain) * height, tail = Mathf.Clamp(mode.t60Seconds * area.width * 0.09f, 2f, area.width * 0.3f);
                p.fillColor = StudioPalette.Fade(palette.Accent, 0.22f);
                p.BeginPath(); p.MoveTo(new Vector2(x, bottom)); p.LineTo(new Vector2(x, bottom - h)); p.LineTo(new Vector2(Mathf.Min(area.xMax, x + tail), bottom)); p.ClosePath(); p.Fill();
                p.Line(new Vector2(x, bottom), new Vector2(x, bottom - h), palette.Accent, 2f);
            }
        }

        private void DrawTexture(Painter2D p, Rect area, KlangContinuousSynthNode node)
        {
            // The model's own output, rendered once: what you see is what it sounds like.
            var source = new ContinuousSource(node, 7);
            var mono = new float[24000];
            PreviewDrive drive = PreviewDrive.Default;
            for (int at = 0; at + 256 <= mono.Length; at += 256) source.Render(mono, at, 256, 1f, drive, 48000f);
            DrawPeaks(p, area, PreviewClip.PeaksOf(mono, mono.Length, 256), Palette.Accent);
        }

        private void DrawBlend(Painter2D p, Rect area, KlangBlendNode blend)
        {
            int count = blend.children.Count;
            if (blend.positions.Count == 0) { DrawSteps(p, area, count, stacked: true); return; }
            for (int c = 0; c < count; c++)
            {
                p.fillColor = StudioPalette.Fade(Palette.Accent, 0.16f);
                p.strokeColor = Palette.Accent; p.lineWidth = 1.2f;
                p.BeginPath();
                p.MoveTo(new Vector2(area.xMin, area.yMax));
                for (int i = 0; i <= 40; i++) p.LineTo(new Vector2(area.xMin + area.width * i / 40f, area.yMax - 2f - (area.height - 6f) * EventGraph.BlendWeight(blend, c, i / 40f)));
                p.LineTo(new Vector2(area.xMax, area.yMax));
                p.Fill();
                p.Stroke();
            }
            if (!float.IsNaN(_live)) p.FillRect(new Rect(area.xMin + area.width * Mathf.Clamp01(_live) - 1f, area.yMin, 2f, area.height), Palette.Text);
        }

        private void DrawWeights(Painter2D p, Rect area, KlangRandomNode random)
        {
            float total = 0f, x = area.xMin + 2f;
            for (int i = 0; i < random.children.Count; i++) total += Weight(i);
            if (total <= 0f) return;
            float width = area.width - 4f;
            for (int i = 0; i < random.children.Count; i++)
            {
                float w = width * Weight(i) / total;
                p.FillRect(new Rect(x, area.yMin + 8f, Mathf.Max(1f, w - 2f), area.height - 16f), StudioPalette.Fade(Palette.Text, 0.42f), 2f);
                x += w;
            }
            float Weight(int i) => i < random.weights.Count ? Mathf.Max(0f, random.weights[i]) : 1f;
        }

        /// <summary>A hand of cards. The hollow ones at the end were just played and wait until others had their turn.</summary>
        private void DrawCards(Painter2D p, Rect area, KlangShuffleNode shuffle)
        {
            int count = shuffle.children.Count, waiting = Mathf.Min(shuffle.noRepeat, count - 1);
            if (count == 0) return;
            float step = (area.width - 6f) / count, width = Mathf.Clamp(step - 3f, 2f, 18f);
            for (int i = 0; i < count; i++)
            {
                var card = new Rect(area.xMin + 3f + i * step, area.yMin + (i % 2 == 0 ? 4f : 7f), width, area.height - 11f);
                if (i < count - waiting) { p.FillRect(card, StudioPalette.Fade(Palette.Text, 0.42f), 2f); continue; }
                p.strokeColor = Palette.Virtual; p.lineWidth = 1f;
                p.BeginPath(); p.MoveTo(card.min); p.LineTo(new Vector2(card.xMax, card.yMin)); p.LineTo(card.max); p.LineTo(new Vector2(card.xMin, card.yMax)); p.ClosePath(); p.Stroke();
            }
        }

        private void DrawSteps(Painter2D p, Rect area, int count, IReadOnlyList<string>? names = null, MeshGenerationContext? context = null, bool stacked = false)
        {
            if (count == 0) return;
            if (stacked)
            {
                float h = Mathf.Min(6f, (area.height - 6f) / count - 2f);
                for (int i = 0; i < count; i++) p.FillRect(new Rect(area.xMin + 3f, area.yMin + 3f + i * (h + 2f), area.width - 6f, h), StudioPalette.Fade(Palette.Text, 0.42f), 1.5f);
                return;
            }
            float w = (area.width - 4f) / count;
            for (int i = 0; i < count; i++)
            {
                var cell = new Rect(area.xMin + 2f + i * w, area.yMin + 7f, w - 2f, area.height - 14f);
                p.FillRect(cell, StudioPalette.Fade(Palette.Text, 0.20f), 2f);
                if (names != null && i < names.Count && w > 34f) context?.DrawText(names[i].Length * 6f > w ? names[i].Substring(0, Math.Max(1, (int)(w / 7f))) : names[i], new Vector2(cell.xMin + 4f, cell.center.y - 6f), 10f, Palette.Text);
            }
        }

        private void DrawClips(Painter2D p, Rect area, KlangTimelineNode timeline)
        {
            float end = 0.1f;
            foreach (KlangTimelineNode.Clip clip in timeline.clips) end = Mathf.Max(end, clip.startSeconds + Length(clip));
            float h = Mathf.Min(8f, (area.height - 4f) / Mathf.Max(1, timeline.clips.Count) - 1f);
            for (int i = 0; i < timeline.clips.Count; i++)
            {
                KlangTimelineNode.Clip clip = timeline.clips[i];
                p.FillRect(new Rect(area.xMin + 2f + (area.width - 4f) * clip.startSeconds / end, area.yMin + 2f + i * (h + 1f), Mathf.Max(3f, (area.width - 4f) * Length(clip) / end), h), StudioPalette.Fade(Palette.Text, 0.42f), 1.5f);
            }

            float Length(in KlangTimelineNode.Clip clip)
            {
                if (clip.durationSeconds > 0f) return clip.durationSeconds;
                return EventGraph.Find(_asset, clip.nodeId) is KlangSampleNode { clip: { } audio } ? audio.length : 0.4f;
            }
        }
    }
}
