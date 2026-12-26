#nullable enable
using System.Collections.Generic;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Draws the meters of all strips as one mesh, over the strips. One element and one mesh for the whole mixer keeps a
    /// 60 Hz redraw cheap: no strip is laid out or styled again when a level moves.
    /// </summary>
    internal sealed class MeterBridge : StudioCanvas
    {
        private const int QuadsPerStrip = 34;
        private readonly List<MixerStrip> _strips;
        private QuadBatch _quads;
        private int _capacity;

        public MeterBridge(List<MixerStrip> strips)
        {
            _strips = strips;
            name = "meter-bridge";
            pickingMode = PickingMode.Ignore;
            AddToClassList("klang-meter-bridge");
        }

        protected override void Draw(MeshGenerationContext context, Rect area)
        {
            if (_capacity < _strips.Count * QuadsPerStrip) _quads = QuadBatch.Create(_capacity = _strips.Count * QuadsPerStrip);
            foreach (MixerStrip strip in _strips)
            {
                Rect slot = strip.MeterSlot.ChangeCoordinatesTo(this, strip.MeterSlot.contentRect);
                if (float.IsNaN(slot.width) || slot.height < 20f) continue;
                float width = Mathf.Floor((slot.width - 6f) * 0.5f);
                Channel(new Rect(slot.xMin, slot.yMin, width, slot.height), strip.Left);
                Channel(new Rect(slot.xMin + width + 2f, slot.yMin, width, slot.height), strip.Right);
                // Gain reduction hangs from the top: 24 dB is the full height.
                float x = slot.xMax - 3f, reduction = Mathf.Clamp01(strip.ReductionDb / 24f) * slot.height;
                _quads.Add(new Rect(x, slot.yMin, 3f, slot.height), Palette.Well);
                _quads.Add(new Rect(x, slot.yMin, 3f, reduction), Palette.Accent);
            }
            _quads.Flush(context);
        }

        private void Channel(Rect r, in MeterBallistics level)
        {
            _quads.Add(r, Palette.Well);
            // Peak is the translucent bar, RMS the solid one in front of it.
            Zones(r, level.PeakDb, 0.42f);
            Zones(r, level.RmsDb, 1f);
            if (level.HoldDb > -60f) _quads.Add(new Rect(r.xMin, Mathf.Max(r.yMin, r.yMax - r.height * MixerGraph.ToHeight(level.HoldDb)), r.width, 2f), Palette.Level(level.HoldDb));
        }

        /// <summary>One colour per zone, so the level reads against the scale and not only by its height.</summary>
        private void Zones(Rect r, float db, float alpha)
        {
            Zone(-80f, -18f, Palette.Safe); Zone(-18f, -6f, Palette.Warm); Zone(-6f, 12f, Palette.Hot);

            void Zone(float from, float to, Color color)
            {
                if (db <= from) return;
                float bottom = r.yMax - r.height * MixerGraph.ToHeight(from), top = r.yMax - r.height * MixerGraph.ToHeight(Mathf.Min(db, to));
                _quads.Add(new Rect(r.xMin, top, r.width, bottom - top), StudioPalette.Fade(color, alpha));
            }
        }
    }

    /// <summary>A channel fader on the scale of the meter next to it. A click does not make it jump; dragging moves it.</summary>
    internal sealed class Fader : DragControl
    {
        private readonly Face _face;
        private float _db;

        public Fader()
        {
            AddToClassList("klang-fader");
            tooltip = "Drag. Shift for small steps, arrows for 0.5 dB, double-click for 0 dB";
            Add(_face = new Face(this));
        }

        public event System.Action<float>? Changed;

        public float Db { get => _db; set { float v = Mathf.Clamp(value, -80f, 12f); if (v == _db) return; _db = v; _face.MarkDirtyRepaint(); Changed?.Invoke(v); } }
        public void SetWithoutNotify(float db) { if (_db == db) return; _db = db; _face.MarkDirtyRepaint(); }

        protected override bool Press(Vector2 local) => false;
        protected override void Drag(Vector2 delta, Vector2 local, bool fine) => Db = MixerGraph.ToDb(MixerGraph.ToHeight(_db) - delta.y / Mathf.Max(40f, layout.height));
        protected override void Reset() => Db = 0f;
        protected override void Nudge(Vector2Int direction, bool fine) => Db = Mathf.Max(-60f, _db) + (direction.x + direction.y) * (fine ? 0.1f : 0.5f);

        private sealed class Face : StudioCanvas
        {
            private readonly Fader _owner;
            public Face(Fader owner) { _owner = owner; pickingMode = PickingMode.Ignore; style.flexGrow = 1; }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float x = area.xMax - 12f;
                foreach (float db in MixerGraph.Ticks)
                {
                    float at = area.yMax - area.height * MixerGraph.ToHeight(db);
                    p.Line(new Vector2(x - 7f, at), new Vector2(x + 7f, at), db == 0f ? Palette.Faint : Palette.Grid);
                    if (db == 12f || db == -60f || area.height < 150f && db != 0f && db != -12f && db != -24f) continue;
                    string text = Mathf.Abs(db).ToString("0");
                    context.DrawText(text, new Vector2(x - 11f - text.Length * 5.4f, at - 6f), 9f, StudioPalette.Fade(Palette.Text, 0.62f));
                }
                p.FillRect(new Rect(x - 1.5f, area.yMin, 3f, area.height), Palette.Well, 1.5f);
                float y = Mathf.Clamp(area.yMax - area.height * MixerGraph.ToHeight(_owner._db), area.yMin + 5f, area.yMax - 5f);
                var cap = new Rect(x - 9f, y - 5f, 18f, 10f);
                p.FillRect(new Rect(cap.xMin - 1f, cap.yMin - 1f, cap.width + 2f, cap.height + 2f), Palette.Well, 3f);
                p.FillRect(cap, _owner.IsDragging ? Palette.Accent : Palette.Text, 2.5f);
                p.FillRect(new Rect(cap.xMin + 2f, y - 0.75f, cap.width - 4f, 1.5f), Palette.Well);
            }
        }
    }
}
