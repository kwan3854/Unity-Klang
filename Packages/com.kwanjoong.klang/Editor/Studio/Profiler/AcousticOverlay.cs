#nullable enable
using System.Globalization;
using UnityEditor;
using UnityEngine;
using UnityEngine.Rendering;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Draws the last scan into the Scene view: sound paths, the six room rays with distances and wall normals, and the
    /// estimated room. It is registered only while the Profiler tab is open.
    /// </summary>
    internal sealed class AcousticOverlay
    {
        // Handles draw over any scene, so these are the bright tokens of the dark theme in both themes.
        private static readonly Color Clear = new Color32(0x5B, 0xBF, 0x73, 255), Partial = new Color32(0xE0, 0xA9, 0x3B, 255), Blocked = new Color32(0xE5, 0x60, 0x4D, 255), Room = new Color32(0x4C, 0xC2, 0xB0, 255), Axis = new Color32(0xC4, 0xCC, 0xDA, 255);
        private readonly AcousticProbe _probe;
        private static Texture2D? s_plate;
        private GUIStyle? _label;
        private bool _active;

        public AcousticOverlay(AcousticProbe probe) => _probe = probe;

        public bool Active
        {
            get => _active;
            set
            {
                if (_active == value) return;
                _active = value;
                if (value) SceneView.duringSceneGui += OnScene; else SceneView.duringSceneGui -= OnScene;
                SceneView.RepaintAll();
            }
        }

        public static Color ColorOf(PathState state) => state == PathState.Clear ? Clear : state == PathState.Partial ? Partial : Blocked;

        private void OnScene(SceneView view)
        {
            if (Event.current.type == EventType.Repaint) Draw();
        }

        public void Draw()
        {
            if (_label == null || s_plate == null)
            {
                // White text needs its own dark ground: the scene behind it can be any colour.
                if (s_plate == null) { s_plate = new Texture2D(1, 1) { hideFlags = HideFlags.HideAndDontSave }; s_plate.SetPixel(0, 0, new Color(0.08f, 0.09f, 0.1f, 0.78f)); s_plate.Apply(); }
                _label = new GUIStyle(EditorStyles.miniBoldLabel) { normal = { textColor = Color.white, background = s_plate }, padding = new RectOffset(4, 4, 1, 1) };
            }
            CompareFunction previous = Handles.zTest;
            Color color = Handles.color;
            Handles.zTest = CompareFunction.Always;
            DrawRoom();
            foreach (AcousticPath path in _probe.Paths) DrawPath(path);
            Handles.color = Color.white;
            Handles.DrawWireDisc(_probe.Listener, Vector3.up, 0.18f, 2f);
            Handles.Label(_probe.Listener + Vector3.up * 0.28f, "Listener", _label);
            Handles.zTest = previous;
            Handles.color = color;
        }

        private void DrawRoom()
        {
            var lines = Handles.zTest;
            Vector3 min = _probe.Listener, max = _probe.Listener;
            foreach (AcousticAxis axis in _probe.Axes)
            {
                Vector3 end = _probe.Listener + axis.Direction * (axis.Hit ? axis.Distance : 3f);
                min = Vector3.Min(min, end); max = Vector3.Max(max, end);
                Handles.color = Axis;
                if (!axis.Hit) { Handles.DrawDottedLine(_probe.Listener, end, 3f); Handles.Label(end, "open", _label); continue; }
                Handles.DrawLine(_probe.Listener, axis.Point, 1f);
                Handles.DrawWireDisc(axis.Point, axis.Normal, 0.12f, 1.5f);
                Handles.DrawLine(axis.Point, axis.Point + axis.Normal * 0.35f, 2.5f);
                Handles.Label(axis.Point + axis.Normal * 0.4f, axis.Distance.ToString("0.0", CultureInfo.InvariantCulture) + " m " + axis.Material, _label);
            }
            if (!_probe.IsClosed) return;
            Handles.color = Room;
            Handles.zTest = CompareFunction.LessEqual;
            Handles.DrawWireCube((min + max) * 0.5f, max - min);
            Handles.color = StudioPalette.Fade(Room, 0.35f);
            Handles.zTest = CompareFunction.Greater;
            Handles.DrawWireCube((min + max) * 0.5f, max - min);
            Handles.zTest = lines;
        }

        private void DrawPath(AcousticPath path)
        {
            Color color = ColorOf(path.State);
            for (int ray = 0; ray < path.Ends.Length; ray++)
            {
                // Each ray keeps its own result, so a partly blocked path shows which side is covered.
                Handles.color = path.Blocked[ray] ? Blocked : ray == 0 ? color : StudioPalette.Fade(color, 0.6f);
                float width = ray == 0 ? 3f : 1f;
                if (!path.Blocked[ray]) { Handles.DrawLine(_probe.Listener, path.Ends[ray], width); continue; }
                Handles.DrawLine(_probe.Listener, path.Hits[ray], width);
                Handles.DrawDottedLine(path.Hits[ray], path.Ends[ray], 4f);
                if (ray == 0) Handles.SphereHandleCap(0, path.Hits[ray], Quaternion.identity, 0.12f, EventType.Repaint);
            }
            Handles.color = color;
            Handles.DrawWireDisc(path.Emitter, Vector3.up, 0.2f, 2f);
            Handles.Label(path.Emitter + Vector3.up * 0.3f, path.Label + ": " + Describe(path), _label);
        }

        public static string Describe(AcousticPath path) => path.State switch
        {
            PathState.Clear => "clear, " + path.Distance.ToString("0.0", CultureInfo.InvariantCulture) + " m",
            PathState.Partial => "partly blocked, " + path.TransmittedDb.ToString("0", CultureInfo.InvariantCulture) + " dB, " + Units.Hertz(path.LowPassHz),
            _ => "blocked, " + path.TransmittedDb.ToString("0", CultureInfo.InvariantCulture) + " dB, " + Units.Hertz(path.LowPassHz),
        };
    }
}
