#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Native;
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
        private readonly Column _bus, _occlusion, _hdr, _score, _mode, _pick;
        private Vector3 _listener;
        private LiveData? _live;
        private float _width = 1000f;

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
            _bus = Text("Bus", 76, false, static v => MixerGraph.DisplayName(v.Bus));
            Number("Audible", 74, static v => PreviewMath.ToDb(v.Audibility) > -100f ? PreviewMath.ToDb(v.Audibility).ToString("0.0", CultureInfo.InvariantCulture) + " dB" : "silent");
            _hdr = Number("HDR", 62, v => Record(v, out NativeVoiceRecord r) ? Signed(r.hdr_gain_db) + " dB" : "");
            _score = Number("Score", 56, v => Record(v, out NativeVoiceRecord r) ? r.score.ToString("0", CultureInfo.InvariantCulture) : "");
            _occlusion = Number("Occlusion", 74, static v => Units.Percent(v.Occlusion));
            Number("Distance", 74, v => HasPosition(v) ? Vector3.Distance(v.Position, _listener).ToString("0.0", CultureInfo.InvariantCulture) + " m" : "2D");
            _mode = Text("Path", 78, false, v => Record(v, out NativeVoiceRecord r) ? LiveData.SpatialName(r.spatial) : "");
            columns.Add(new Column { title = "State", width = 76, minWidth = 72, makeCell = static () => new StateCell(), bindCell = (e, i) => ((StateCell)e).Show(_voices[i].IsVirtual != 0) });
            columns.Add(_pick = new Column
            {
                title = "", width = 108, minWidth = 30, resizable = false,
                makeCell = () => { StudioButton button = null!; button = new StudioButton(Icon.Target, "Pick in Scene", "Select the nearest object at this voice's position, and look at it", () => Pick((int)button.userData), "klang-button--quiet", "klang-hide-text"); button.style.height = 20; return button; },
                bindCell = (e, i) => { e.userData = i; e.SetEnabled(HasPosition(_voices[i])); },
            });
            itemsChosen += _ => Pick(selectedIndex);
            selectedIndicesChanged += _ =>
            {
                Selected = selectedIndex >= 0 && selectedIndex < _rows.Count ? _voices[selectedIndex].Handle : default;
                Chosen?.Invoke();
            };
            RegisterCallback<GeometryChangedEvent>(e => { _width = e.newRect.width; Fit(); });
            Fit();
        }

        /// <summary>The chosen voice. It stays chosen while the rows change places, and until it ends.</summary>
        public KlangHandle Selected { get; private set; }
        public event Action? Chosen;

        /// <summary>
        /// A narrow table gives up the words on the pick button first, then the bus and what explains a decision. The columns of
        /// the engine's voice records are there only when it sends them, and occlusion only when it does not.
        /// </summary>
        private void Fit()
        {
            bool narrow = _width < 600f, live = _live != null;
            Set(_bus, !narrow);
            Set(_occlusion, !live);
            Set(_hdr, live);
            Set(_score, live && !narrow);
            Set(_mode, live && _width >= 520f);
            float wanted = _width < (live ? 800f : 600f) ? 32f : 108f;
            if (_pick.width.value != wanted) _pick.width = wanted;

            static void Set(Column column, bool visible) { if (column.visible != visible) column.visible = visible; }
        }

        private static string Signed(float v) => v.ToString("+0.0;-0.0;0.0", CultureInfo.InvariantCulture);

        private bool Record(in KlangVoiceInfo voice, out NativeVoiceRecord record)
        {
            record = default;
            return _live != null && _live.TryFind(voice.Handle, out record);
        }

        public int Count => _rows.Count;
        public ReadOnlySpan<KlangVoiceInfo> Voices => new ReadOnlySpan<KlangVoiceInfo>(_voices, 0, _rows.Count);
        /// <summary>The contract has no flag for "no position", so the exact origin counts as one.</summary>
        public static bool HasPosition(in KlangVoiceInfo voice) => voice.Position != Vector3.zero;

        private Column Text(string title, float width, bool stretch, Func<KlangVoiceInfo, string> text) => Add(new Column { title = title, width = width, minWidth = 50, stretchable = stretch, makeCell = static () => Ui.Text("", "klang-voices__cell"), bindCell = (e, i) => ((Label)e).Set(text(_voices[i])) });
        private Column Number(string title, float width, Func<KlangVoiceInfo, string> text) => Add(new Column { title = title, width = width, minWidth = width, makeCell = static () => Ui.Number("", "klang-voices__cell"), bindCell = (e, i) => ((Label)e).Set(text(_voices[i])) });

        private Column Add(Column column) { columns.Add(column); return column; }

        /// <param name="live">Voice records of the same engine, or null when it has none.</param>
        public void Read(IKlangTelemetry? telemetry, Vector3 listener, LiveData? live = null)
        {
            _listener = listener;
            if (live != _live) { _live = live; Fit(); }
            int count = telemetry != null ? Mathf.Clamp(telemetry.CopyVoices(_voices), 0, MaxVoices) : 0;
            bool same = count == _rows.Count;
            while (_rows.Count < count) _rows.Add(_rows.Count);
            if (_rows.Count > count) _rows.RemoveRange(count, _rows.Count - count);
            Follow();
            if (count > 0 || !same) RefreshItems();
        }

        private void Follow()
        {
            if (!Selected.IsAssigned) return;
            int at = -1;
            for (int i = 0; i < _rows.Count && at < 0; i++) if (_voices[i].Handle == Selected) at = i;
            if (at == selectedIndex && at >= 0) return;
            if (at >= 0) { SetSelectionWithoutNotify(new[] { at }); return; }
            Selected = default;
            SetSelectionWithoutNotify(Array.Empty<int>());
            Chosen?.Invoke();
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
