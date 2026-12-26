#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Every voice the engine knows, most audible first, with a way to find it in the scene.</summary>
    internal sealed class VoiceTable : MultiColumnListView
    {
        public const int MaxVoices = 512;
        private readonly KlangVoiceInfo[] _voices = new KlangVoiceInfo[MaxVoices];
        private readonly List<int> _rows = new List<int>();
        private readonly Func<KlangId, string> _nameOf;
        private Vector3 _listener;

        public VoiceTable(Func<KlangId, string> nameOf)
        {
            _nameOf = nameOf;
            name = "voices";
            this.Class("klang-voices");
            fixedItemHeight = 22f;
            selectionType = SelectionType.Single;
            showAlternatingRowBackgrounds = AlternatingRowBackground.ContentOnly;
            itemsSource = _rows;
            makeNoneElement = static () => Ui.Text("No voices. Press Space to audition, or enter Play Mode.", "klang-dim").Class("klang-panel__body");
            Text("Event", 190, true, v => _nameOf(v.Event));
            Text("Bus", 76, false, static v => MixerGraph.DisplayName(v.Bus));
            Number("Audible", 74, static v => PreviewMath.ToDb(v.Audibility) > -100f ? PreviewMath.ToDb(v.Audibility).ToString("0.0", CultureInfo.InvariantCulture) + " dB" : "silent");
            Number("Occlusion", 74, static v => Units.Percent(v.Occlusion));
            Number("Distance", 74, v => HasPosition(v) ? Vector3.Distance(v.Position, _listener).ToString("0.0", CultureInfo.InvariantCulture) + " m" : "2D");
            columns.Add(new Column { title = "State", width = 76, minWidth = 72, makeCell = static () => new StateCell(), bindCell = (e, i) => ((StateCell)e).Show(_voices[i].IsVirtual != 0) });
            columns.Add(new Column
            {
                title = "", width = 108, minWidth = 30, resizable = false,
                makeCell = () => { StudioButton button = null!; button = new StudioButton(Icon.Target, "Pick in Scene", "Select the nearest object at this voice's position, and look at it", () => Pick((int)button.userData), "klang-button--quiet", "klang-hide-text"); button.style.height = 20; return button; },
                bindCell = (e, i) => { e.userData = i; e.SetEnabled(HasPosition(_voices[i])); },
            });
            itemsChosen += _ => Pick(selectedIndex);
            RegisterCallback<GeometryChangedEvent>(e => Fit(e.newRect.width));
        }

        /// <summary>A narrow table keeps every number and gives up the bus and the words on the pick button.</summary>
        private void Fit(float width)
        {
            bool narrow = width < 600f;
            if (columns[1].visible == narrow) columns[1].visible = !narrow;
            Column pick = columns[columns.Count - 1];
            float wanted = narrow ? 32f : 108f;
            if (pick.width.value != wanted) pick.width = wanted;
        }

        public int Count => _rows.Count;
        public ReadOnlySpan<KlangVoiceInfo> Voices => new ReadOnlySpan<KlangVoiceInfo>(_voices, 0, _rows.Count);
        /// <summary>The contract has no flag for "no position", so the exact origin counts as one.</summary>
        public static bool HasPosition(in KlangVoiceInfo voice) => voice.Position != Vector3.zero;

        private void Text(string title, float width, bool stretch, Func<KlangVoiceInfo, string> text) => columns.Add(new Column { title = title, width = width, minWidth = 50, stretchable = stretch, makeCell = static () => Ui.Text("", "klang-voices__cell"), bindCell = (e, i) => ((Label)e).Set(text(_voices[i])) });
        private void Number(string title, float width, Func<KlangVoiceInfo, string> text) => columns.Add(new Column { title = title, width = width, minWidth = width, makeCell = static () => Ui.Number("", "klang-voices__cell"), bindCell = (e, i) => ((Label)e).Set(text(_voices[i])) });

        public void Read(IKlangTelemetry? telemetry, Vector3 listener)
        {
            _listener = listener;
            int count = telemetry != null ? Mathf.Clamp(telemetry.CopyVoices(_voices), 0, MaxVoices) : 0;
            bool same = count == _rows.Count;
            while (_rows.Count < count) _rows.Add(_rows.Count);
            if (_rows.Count > count) _rows.RemoveRange(count, _rows.Count - count);
            if (count > 0 || !same) RefreshItems();
        }

        /// <summary>Selects the closest object within a quarter of a metre, or just looks at the place.</summary>
        public GameObject? Pick(int index)
        {
            if (index < 0 || index >= _rows.Count || !HasPosition(_voices[index])) return null;
            GameObject? found = Nearest(_voices[index].Position, 0.25f);
            if (found != null) { Selection.activeGameObject = found; EditorGUIUtility.PingObject(found); }
            if (SceneView.lastActiveSceneView != null) SceneView.lastActiveSceneView.Frame(new Bounds(_voices[index].Position, Vector3.one * 2f), false);
            return found;
        }

        public static GameObject? Nearest(Vector3 position, float radius)
        {
            GameObject? best = null;
            float closest = radius * radius;
#if UNITY_6000_7_OR_NEWER
            Transform[] all = UnityEngine.Object.FindObjectsByType<Transform>();
#else
            Transform[] all = UnityEngine.Object.FindObjectsByType<Transform>(FindObjectsSortMode.None);
#endif
            foreach (Transform t in all)
            {
                float d = (t.position - position).sqrMagnitude;
                // Of two objects at the same place the deeper one is the emitter, the other its parent.
                if (d < closest || best != null && d <= closest && t.IsChildOf(best.transform)) { closest = d; best = t.gameObject; }
            }
            return best;
        }

        /// <summary>A filled dot for a real voice, a hollow one for a virtual voice, and the word.</summary>
        private sealed class StateCell : VisualElement
        {
            private readonly Label _text = Ui.Text("");
            private readonly Dot _dot = new Dot();
            public StateCell() => this.Class("klang-row").With(_dot, _text);
            public void Show(bool isVirtual) { _text.Set(isVirtual ? "virtual" : "real"); _dot.IsVirtual = isVirtual; }

            private sealed class Dot : StudioCanvas
            {
                private bool _virtual;
                public Dot() { style.width = 12; style.height = 22; style.marginLeft = 6; }
                public bool IsVirtual { set { if (_virtual == value) return; _virtual = value; MarkDirtyRepaint(); } }
                protected override void Draw(MeshGenerationContext context, Rect area)
                {
                    if (_virtual) context.painter2D.Ring(area.center, 3.5f, Palette.Virtual); else context.painter2D.Dot(area.center, 4f, Palette.Accent);
                }
            }
        }
    }
}
