#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using Klang.LiveLink;
using Klang.Native;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>The scan next to the Scene view overlay: a plan of the room, its figures and one line per sound path.</summary>
    internal sealed class AcousticPanel : VisualElement
    {
        private readonly AcousticProbe _probe = new AcousticProbe();
        private readonly AcousticOverlay _overlay;
        private readonly RoomPlan _plan;
        private readonly Label _room = Ui.Text("", "klang-dim", "klang-wrap"), _volume, _surface, _rt60;
        private readonly VisualElement _paths = new VisualElement(), _portals = new VisualElement { name = "portals" };
        private readonly List<(string, Vector3, Transform?)> _emitters = new List<(string, Vector3, Transform?)>();
        private readonly StudioState _state;
        private readonly StudioButton _toggle;
        private double _next;
        private bool _visible;

        public AcousticPanel(StudioState state)
        {
            _state = state;
            _overlay = new AcousticOverlay(_probe);
            _plan = new RoomPlan(_probe);
            this.Class("klang-profiler__acoustics");
            _toggle = new StudioButton(null, "Scene overlay", "Draw rays, room box and blocked paths in the Scene view while this tab is open", () => { _state.showOverlay = !_state.showOverlay; Apply(); }) { name = "overlay" };
            VisualElement panel = Ui.Panel("Room and occlusion", out VisualElement body, _toggle).Class("klang-panel--fill");
            VisualElement figures = Ui.Row();
            _volume = Ui.Stat(figures, "volume, m³"); _surface = Ui.Stat(figures, "surface, m²"); _rt60 = Ui.Stat(figures, "RT60 1 kHz, s", "Decay time by 60 dB, from the six walls and their absorption");
            var scroll = new ScrollView().Class("klang-grow").With(figures, _room, _plan, _paths, _portals);
            body.Add(scroll);
            Add(panel);
            Apply();
        }

        /// <summary>Portals and paths of the engine that is watched, or null.</summary>
        public LiveData? Live { get => _live; set { _live = value; _overlay.Live = value; _plan.Live = value; } }
        private LiveData? _live;

        public AcousticProbe Probe => _probe;
        public AcousticOverlay Overlay => _overlay;

        public void SetVisible(bool visible)
        {
            _visible = visible;
            if (visible) { _probe.SetMaterials(StudioAssets.FindAll<KlangAcousticMaterialSO>()); _next = 0; }
            Apply();
        }

        private void Apply() { _toggle.IsOn = _state.showOverlay; _overlay.Active = _visible && _state.showOverlay; }

        /// <param name="voices">Voices with a position, by name.</param>
        public void Tick(double now, IReadOnlyList<(string Label, Vector3 Position)> voices)
        {
            if (now < _next) return;
            _next = now + 0.1; // Ten scans a second follow a hand moving an object, at little cost.
            Scan(voices);
        }

        public void Scan(IReadOnlyList<(string Label, Vector3 Position)> voices)
        {
            AudioListener? ears = UnityEngine.Object.FindAnyObjectByType<AudioListener>();
            Vector3 listener = ears != null ? ears.transform.position : SceneView.lastActiveSceneView != null ? SceneView.lastActiveSceneView.camera.transform.position : Vector3.zero;
            _emitters.Clear();
            foreach ((string label, Vector3 position) in voices) if (_emitters.Count < AcousticProbe.MaxEmitters) _emitters.Add((label, position, null));
            foreach (Transform selected in Selection.transforms)
                if (_emitters.Count < AcousticProbe.MaxEmitters && (ears == null || selected != ears.transform)) _emitters.Add((selected.name, selected.position, selected));
            _probe.Scan(listener, ears != null ? ears.transform : null, _emitters);
            Show(ears != null);
            if (_overlay.Active) SceneView.RepaintAll();
        }

        private void Show(bool hasListener)
        {
            _volume.Set(_probe.IsClosed ? _probe.Volume.ToString("0", CultureInfo.InvariantCulture) : "open");
            _surface.Set(_probe.IsClosed ? _probe.Surface.ToString("0", CultureInfo.InvariantCulture) : "-");
            _rt60.Set(_probe.IsClosed ? _probe.Rt60.ToString("0.00", CultureInfo.InvariantCulture) : "-");
            _room.Set((hasListener ? "From the Audio Listener. " : "No Audio Listener in the scene: from the Scene camera. ") + (_probe.IsClosed ? "" : "At least one side is open, so there is no room reverb."));
            _plan.MarkDirtyRepaint();
            while (_paths.childCount < _probe.Paths.Count) _paths.Add(new PathRow());
            while (_paths.childCount > _probe.Paths.Count) _paths.RemoveAt(_paths.childCount - 1);
            for (int i = 0; i < _probe.Paths.Count; i++) ((PathRow)_paths[i]).Show(_probe.Paths[i]);
            _hint.Show(_probe.Paths.Count == 0);
            if (_hint.parent == null) _paths.parent.Add(_hint);
            ShowPortals();
        }

        /// <summary>The ways the engine has found for the chosen voice, and how far each portal is open.</summary>
        private void ShowPortals()
        {
            int lines = 0;
            if (_live != null)
            {
                foreach (KlangLinkPath item in _live.Paths) Line(PortalText.Title(item.Path), PortalText.Describe(item.Path));
                foreach (NativePortalDesc portal in _live.Portals) if (lines < 24) Line("Portal " + portal.id, PortalText.Openness(portal.openness));
            }

            while (_portals.childCount > lines) _portals.RemoveAt(_portals.childCount - 1);

            void Line(string title, string detail)
            {
                if (_portals.childCount == lines) _portals.Add(new VisualElement().Class("klang-path").With(Ui.Text("", "klang-ellipsis"), Ui.Spacer(), Ui.Number()));
                VisualElement row = _portals[lines++];
                ((Label)row[0]).Set(title);
                ((Label)row[2]).Set(detail);
            }
        }

        private readonly Label _hint = Ui.Text("Select an object in the scene, or play a sound with a position, to see its path to the listener.", "klang-dim", "klang-wrap");

        public void Release() => _overlay.Active = false;

        /// <summary>Solid, half or crossed mark, name, and what the walls take away.</summary>
        private sealed class PathRow : VisualElement
        {
            private readonly Label _name = Ui.Text("", "klang-ellipsis"), _state = Ui.Number();
            private readonly Mark _mark = new Mark();
            public PathRow() => this.Class("klang-path").With(_mark, _name, Ui.Spacer(), _state);
            public void Show(AcousticPath path) { _name.Set(path.Label); _state.Set(AcousticOverlay.Describe(path)); _mark.State = path.State; }

            private sealed class Mark : StudioCanvas
            {
                private PathState _state;
                public Mark() { AddToClassList("klang-path__mark"); }
                public PathState State { set { if (_state == value) return; _state = value; MarkDirtyRepaint(); } }

                protected override void Draw(MeshGenerationContext context, Rect area)
                {
                    Painter2D p = context.painter2D;
                    Vector2 left = new Vector2(area.xMin, area.center.y), right = new Vector2(area.xMax, area.center.y);
                    if (_state == PathState.Clear) p.Line(left, right, Palette.Safe, 2.5f);
                    else if (_state == PathState.Partial) p.Dashed(left, right, Palette.Warm, 2.5f, 3f);
                    else { p.Line(left, new Vector2(area.center.x - 1f, area.center.y), Palette.Hot, 2.5f); p.Line(new Vector2(area.center.x + 1f, area.yMin), new Vector2(area.center.x + 1f, area.yMax), Palette.Hot, 2.5f); }
                }
            }
        }

        /// <summary>The room from above, in metres, with the listener in the middle.</summary>
        private sealed class RoomPlan : StudioCanvas
        {
            private readonly AcousticProbe _probe;
            public LiveData? Live;
            public RoomPlan(AcousticProbe probe) { _probe = probe; AddToClassList("klang-room"); tooltip = "Plan of the room from above, X to the right and Z up"; }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                float reach = 2f;
                foreach (int i in new[] { 0, 1, 4, 5 }) if (_probe.Axes[i].Hit) reach = Mathf.Max(reach, _probe.Axes[i].Distance);
                foreach (AcousticPath path in _probe.Paths) reach = Mathf.Max(reach, Mathf.Max(Mathf.Abs(path.Emitter.x - _probe.Listener.x), Mathf.Abs(path.Emitter.z - _probe.Listener.z)));
                float scale = Mathf.Min(area.width * 0.5f - 34f, area.height * 0.5f - 18f) / reach;
                Vector2 At(Vector3 world) => area.center + new Vector2(world.x - _probe.Listener.x, _probe.Listener.z - world.z) * scale;

                float right = Reach(0), left = Reach(1), up = Reach(4), down = Reach(5);
                var room = new Rect(area.center.x - left * scale, area.center.y - up * scale, (left + right) * scale, (up + down) * scale);
                if (_probe.IsClosed) { p.FillRect(room, StudioPalette.Fade(Palette.Accent, 0.10f)); }
                foreach (int i in new[] { 0, 1, 4, 5 })
                {
                    AcousticAxis axis = _probe.Axes[i];
                    var direction = new Vector2(axis.Direction.x, -axis.Direction.z);
                    Vector2 end = area.center + direction * (axis.Hit ? axis.Distance : reach) * scale, across = new Vector2(direction.y, direction.x);
                    if (axis.Hit)
                    {
                        p.Line(area.center, end, Palette.Grid);
                        float half = i < 2 ? room.height * 0.5f : room.width * 0.5f;
                        Vector2 middle = i < 2 ? new Vector2(end.x, room.center.y) : new Vector2(room.center.x, end.y);
                        if (_probe.IsClosed) p.Line(middle - across * half, middle + across * half, Palette.Accent, 2f); else p.Line(end - across * 14f, end + across * 14f, Palette.Accent, 2f);
                    }
                    else p.Dashed(area.center, end, Palette.Faint);
                    string text = axis.Hit ? axis.Distance.ToString("0.0", CultureInfo.InvariantCulture) + " m" : "open";
                    float width = text.Length * 5.4f;
                    context.DrawText(text, i == 0 ? end + new Vector2(5f, -6f) : i == 1 ? end - new Vector2(width + 5f, 6f) : i == 4 ? end - new Vector2(width * 0.5f, 15f) : end + new Vector2(-width * 0.5f, 3f), 10f, Palette.Text);
                }
                foreach (AcousticPath path in _probe.Paths)
                {
                    Color color = path.State == PathState.Clear ? Palette.Safe : path.State == PathState.Partial ? Palette.Warm : Palette.Hot;
                    if (path.State == PathState.Partial) p.Dashed(area.center, At(path.Emitter), color, 2f); else p.Line(area.center, At(path.Blocked[0] ? path.Hits[0] : path.Emitter), color, 2f);
                    if (path.Blocked[0]) { p.Dashed(At(path.Hits[0]), At(path.Emitter), StudioPalette.Fade(color, 0.7f), 1f, 2f); p.Dot(At(path.Hits[0]), 3f, color); }
                    p.Dot(At(path.Emitter), 5f, Palette.Well); p.Dot(At(path.Emitter), 4f, color);
                }
                if (Live != null)
                    foreach (NativePortalDesc portal in Live.Portals)
                    {
                        // Two leaves that draw back as the portal opens.
                        Vector3 middle = PortalText.Center(portal), half = PortalText.Right(portal) * portal.half_width_m;
                        Vector2 a = At(middle - half), b = At(middle + half), c = (a + b) * 0.5f;
                        if (!area.Contains(c)) continue;
                        p.Line(a, Vector2.Lerp(c, a, portal.openness), Palette.Text, 3f);
                        p.Line(b, Vector2.Lerp(c, b, portal.openness), Palette.Text, 3f);
                        p.Dot(a, 2.5f, Palette.Text); p.Dot(b, 2.5f, Palette.Text);
                    }
                p.Dot(area.center, 6f, Palette.Well); p.Dot(area.center, 5f, Palette.Text);

                float Reach(int i) => _probe.Axes[i].Hit ? _probe.Axes[i].Distance : reach;
            }
        }
    }
}
