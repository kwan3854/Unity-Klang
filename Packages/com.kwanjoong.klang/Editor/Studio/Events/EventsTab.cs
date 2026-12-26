#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEditor.UIElements;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Tab 1: browse events, build them from layers, and play them with live parameters.</summary>
    internal sealed class EventsTab : StudioTab, IEventEditor, IDisposable
    {
        private readonly AssetPicker<KlangEventSO> _picker;
        private readonly TextField _key;
        private readonly ToolbarSearchField _search;
        private readonly ScrollView _list = new ScrollView().Class("klang-browser__list"), _rows = new ScrollView().Class("klang-grow"), _inspector = new ScrollView().Class("klang-inspector");
        private readonly VisualElement _body = new VisualElement().Class("klang-grow"), _toolbar;
        private readonly RtpcPanel _parameters;
        private readonly StudioButton _reroll, _compare;
        private readonly Label _message = Ui.Text("", "klang-dim", "klang-ellipsis");
        private readonly List<EventNodeRow> _nodeRows = new List<EventNodeRow>();
        private const string Remote = "Parameters go to the connected game. Disconnect to edit or play this event";
        private SerializedObject? _serialized;
        private KlangEventSO? _saved;
        private int _selected;
        private uint _seed = 1;

        public EventsTab(StudioSession session, StudioState state) : base(session, state)
        {
            _picker = new AssetPicker<KlangEventSO>("Event", Open, static () => StudioAssets.Create<KlangEventSO>("New Event"));
            _key = new TextField { isDelayed = true, tooltip = "Key: the readable name gameplay code uses, such as Foley/Pot/Hit" }.Class("klang-picker__key");
            _key.RegisterValueChangedCallback(e => { if (Asset != null) { StudioAssets.SetKey(Asset, e.newValue); BuildList(); } });
            _reroll = new StudioButton(Icon.Reroll, "Reroll", "Play with new random choices", Reroll) { name = "reroll" };
            _compare = new StudioButton(null, "A | B", "Switch between the edited event (A) and the saved file (B), at the same loudness", ToggleCompare) { name = "compare" };
            _picker.With(_key, Ui.Spacer(), _message, _reroll, _compare);

            _search = new ToolbarSearchField().Class("klang-browser__search");
            _search.RegisterValueChangedCallback(_ => BuildList());
            VisualElement browser = new VisualElement().Class("klang-browser").With(_search, _list);

            _toolbar = Ui.Row(Ui.Text("LAYER"), Ui.Text("SOURCE").Class("klang-grow"), Ui.Text("IN PARENT"), Ui.Text("GAIN"), Ui.Text("PITCH"), Ui.Text("DELAY"), Ui.Text("")).Class("klang-node-head");
            string[] columns = { "klang-node__name", "", "klang-node__parent", "klang-node__gain", "klang-node__pitch", "klang-node__delay", "klang-node__tools" };
            for (int i = 0; i < columns.Length; i++) if (columns[i].Length > 0) _toolbar[i].AddToClassList(columns[i]);

            _parameters = new RtpcPanel(session);
            VisualElement center = new VisualElement().Class("klang-events__center").With(_body, _parameters);
            this.With(_picker, new VisualElement().Class("klang-row", "klang-grow").With(browser, center, _inspector));
            this[1].style.alignItems = Align.Stretch;
            Undo.postprocessModifications += OnModified;
            Refresh();
        }

        public KlangEventSO? Asset => State.openEvent;
        public RtpcPanel Parameters => _parameters;
        public IReadOnlyList<EventNodeRow> Rows => _nodeRows;
        public int SelectedNode => _selected;

        public void Dispose()
        {
            Undo.postprocessModifications -= OnModified;
            _serialized?.Dispose();
        }

        // The inspector writes through Unity's own fields. This is how the rows hear about it.
        private UndoPropertyModification[] OnModified(UndoPropertyModification[] changes)
        {
            foreach (UndoPropertyModification change in changes)
                if (Asset != null && change.currentValue?.target == Asset) { schedule.Execute(SyncRows); break; }
            return changes;
        }

        public void Open(KlangEventSO? asset)
        {
            Session.StopAll();
            State.openEvent = asset;
            _selected = 0;
            _saved = null;
            _compare.IsOn = false;
            Refresh();
        }

        public override void Refresh()
        {
            _picker.SetWithoutNotify(Asset);
            _key.SetValueWithoutNotify(Asset != null ? Asset.Key : "");
            // A connected game has its own copy of the event. An edit here would go into the asset and not into the game.
            bool isFixed = Session.IsRemote;
            _key.SetEnabled(Asset != null && !isFixed);
            _reroll.SetEnabled(Asset != null && !isFixed);
            _compare.SetEnabled(Asset != null && !isFixed && Session.Backend != StudioBackend.RunningEngine);
            _rows.contentContainer.SetEnabled(!isFixed);
            if (isFixed) _message.text = Remote; else if (_message.text == Remote) _message.text = "";
            _message.tooltip = _message.text;
            BuildList();
            BuildRows();
            BuildInspector();
            _parameters.Show(Asset);
        }

        // ---- browser ----

        private void BuildList()
        {
            _list.Clear();
            List<KlangEventSO> events = StudioAssets.FindAll<KlangEventSO>();
            string filter = _search.value ?? "", group = "\0";
            foreach (KlangEventSO asset in events)
            {
                string title = StudioAssets.Title(asset);
                if (filter.Length > 0 && title.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0) continue;
                int slash = title.IndexOf('/');
                string folder = slash > 0 ? title.Substring(0, slash) : "";
                if (folder != group) { group = folder; _list.Add(Ui.Text(folder.Length > 0 ? folder.ToUpperInvariant() : "NO FOLDER", "klang-browser__group")); }
                var item = new Button(() => Open(asset)) { text = slash > 0 ? title.Substring(slash + 1) : title, tooltip = title };
                item.ClearClassList();
                item.AddToClassList("klang-browser__item");
                item.EnableInClassList("klang-on", asset == Asset);
                _list.Add(item);
            }
            if (_list.childCount == 0) _list.Add(Ui.Text(events.Count == 0 ? "No events yet" : "No match", "klang-browser__group"));
        }

        public override void FocusSearch() => _search.Q<TextField>()?.Focus();

        // ---- layers ----

        private void BuildRows()
        {
            _body.Clear(); _rows.Clear(); _nodeRows.Clear();
            if (Asset == null)
            {
                VisualElement empty = Ui.Empty(Icon.Event, "No event open", "Pick an event on the left, or drop audio clips here to create one.",
                    new StudioButton(Icon.Plus, "New event", "Create an empty event", () => Open(StudioAssets.Create<KlangEventSO>("New Event")), "klang-button--primary") { name = "new-event" });
                ClipDrop.Register(empty, clips =>
                {
                    Open(StudioAssets.Create<KlangEventSO>(clips[0].name));
                    DropClips(0, clips);
                });
                _body.Add(empty);
                return;
            }

            if (EventGraph.Find(Asset, Asset.rootId) == null)
            {
                VisualElement empty = Ui.Empty(Icon.Sample, "This event has no layers", "Drop audio clips here, or start from a synth.",
                    new StudioButton(Icon.Random, "Random", "A Random container for clips", () => AddLayer(0, typeof(KlangRandomNode))),
                    new StudioButton(Icon.Blend, "Layers", "Several layers at once, or crossfaded by a parameter", () => AddLayer(0, typeof(KlangBlendNode))),
                    new StudioButton(Icon.ModalSynth, "Modal synth", "A struck material, without any clip", () => AddLayer(0, typeof(KlangModalSynthNode)), "klang-button--primary"));
                ClipDrop.Register(empty, clips => DropClips(0, clips));
                _body.Add(empty);
                return;
            }

            foreach (EventGraph.Row row in EventGraph.Rows(Asset))
            {
                var view = new EventNodeRow(this, Asset, row) { name = "node-" + row.Node.id };
                view.EnableInClassList("klang-on", row.Node.id == _selected);
                _nodeRows.Add(view);
                _rows.Add(view);
            }
            StudioButton? add = null;
            add = new StudioButton(Icon.Plus, "Add layer", "Add a layer to the selected container", () => ShowAddMenu(_selected != 0 ? _selected : Asset.rootId, add!), "klang-button--quiet");
            VisualElement drop = new VisualElement().Class("klang-drop").With(Ui.Row(add, Ui.Text("or drop clips here", "klang-dim")));
            ClipDrop.Register(drop, clips => DropClips(0, clips));
            _rows.Add(drop);
            _body.With(_toolbar, _rows);
        }

        private void SyncRows()
        {
            if (Asset == null) return;
            if (EventGraph.Rows(Asset).Count != _nodeRows.Count) { BuildRows(); return; }
            foreach (EventNodeRow row in _nodeRows) row.Sync();
            _parameters.Show(Asset);
        }

        public void Select(int nodeId)
        {
            if (_selected == nodeId) return;
            _selected = nodeId;
            foreach (EventNodeRow row in _nodeRows) row.EnableInClassList("klang-on", row.NodeId == nodeId);
            BuildInspector();
        }

        public void Edited(bool structure)
        {
            if (Asset != null) Session.Preview.Register(Asset);
            if (!structure) { SyncRows(); return; }
            if (Asset != null && EventGraph.Find(Asset, _selected) == null) _selected = 0;
            // Rebuilding inside a pointer event would pull the row from under the pointer.
            schedule.Execute(() => { BuildRows(); BuildInspector(); _parameters.Show(Asset); });
        }

        public void AddLayer(int parentId, Type type, Action<KlangNode>? setup = null)
        {
            if (Asset == null || Session.IsRemote) return;
            _selected = EventGraph.Add(Asset, parentId, type, setup).id;
            Edited(true);
        }

        public void DropClips(int nodeId, List<AudioClip> clips)
        {
            if (Asset == null || clips.Count == 0 || Session.IsRemote) return;
            if (EventGraph.Find(Asset, nodeId) is KlangSampleNode sample && clips.Count == 1)
            {
                EventGraph.Edit(Asset, "Set Clip", () => { sample.clip = clips[0]; sample.label = clips[0].name; });
                Edited(false);
                return;
            }
            int parent = nodeId;
            if (parent == 0 || EventGraph.Find(Asset, parent) is { } target && !EventGraph.IsContainer(target))
                parent = clips.Count > 1 || EventGraph.Find(Asset, Asset.rootId) == null ? EventGraph.Add(Asset, 0, typeof(KlangRandomNode), n => n.label = clips[0].name).id : Asset.rootId;
            foreach (AudioClip clip in clips) EventGraph.Add(Asset, parent, typeof(KlangSampleNode), n => { ((KlangSampleNode)n).clip = clip; n.label = clip.name; });
            Edited(true);
        }

        private void ShowAddMenu(int parentId, VisualElement anchor)
        {
            var menu = new GenericMenu();
            foreach (Type type in EventGraph.NodeTypes) menu.AddItem(new GUIContent(EventGraph.KindName(type)), false, () => AddLayer(parentId, type));
            menu.DropDown(anchor.worldBound);
        }

        public void ShowMenu(int id, VisualElement anchor)
        {
            if (Asset == null || Session.IsRemote || !(EventGraph.Find(Asset, id) is { } node)) return;
            var menu = new GenericMenu();
            foreach (Type type in EventGraph.NodeTypes)
                menu.AddItem(new GUIContent((EventGraph.IsContainer(node) ? "Add Child/" : "Add Next To It/") + EventGraph.KindName(type)), false, () => AddLayer(id, type));
            if (node is KlangBlendNode blend)
            {
                menu.AddItem(new GUIContent("Crossfade by Parameter"), blend.positions.Count > 0, () => { ToggleCrossfade(blend); Edited(true); });
                if (blend.positions.Count > 0) menu.AddItem(new GUIContent("Crossfade in a Straight Line"), blend.linear, () => { EventGraph.Edit(Asset, "Blend Curve", () => blend.linear = !blend.linear); Edited(true); });
            }
            menu.AddSeparator("");
            menu.AddItem(new GUIContent("Move Up"), false, () => { if (EventGraph.Move(Asset, id, -1)) Edited(true); });
            menu.AddItem(new GUIContent("Move Down"), false, () => { if (EventGraph.Move(Asset, id, 1)) Edited(true); });
            menu.AddItem(new GUIContent("Duplicate"), false, () => { if (EventGraph.Duplicate(Asset, id) != null) Edited(true); });
            menu.AddSeparator("");
            menu.AddItem(new GUIContent("Delete"), false, () => { EventGraph.Remove(Asset, id); Edited(true); });
            menu.DropDown(anchor.worldBound);
        }

        private void ToggleCrossfade(KlangBlendNode blend) => EventGraph.Edit(Asset!, "Blend Mode", () =>
        {
            bool on = blend.positions.Count == 0;
            blend.positions.Clear();
            for (int i = 0; on && i < blend.children.Count; i++) blend.positions.Add(blend.children.Count > 1 ? i / (blend.children.Count - 1f) : 0f);
        });

        // ---- inspector ----

        private void BuildInspector()
        {
            _inspector.Clear();
            _serialized?.Dispose();
            _serialized = null;
            if (Asset == null) return;
            _serialized = new SerializedObject(Asset);

            KlangNode? node = EventGraph.Find(Asset, _selected);
            VisualElement layer = Ui.Panel(node != null ? EventGraph.KindName(node.GetType()) + " layer" : "Layer", out VisualElement body);
            if (node == null) body.Add(Ui.Text("Select a layer to edit it.", "klang-dim"));
            else
            {
                string path = EventNodeRow.PathOf(Asset, node.id);
                SerializedProperty end = _serialized.FindProperty(path).GetEndProperty(), property = _serialized.FindProperty(path);
                for (bool enter = true; property.NextVisible(enter) && !SerializedProperty.EqualContents(property, end); enter = false)
                    if (property.name != "id" && property.name != "children" && property.name != "gainDb") body.Add(StudioAssets.Field(_serialized, property.propertyPath, property.displayName));
            }
            _inspector.Add(layer);

            VisualElement routing = Ui.Panel("Event", out VisualElement fields);
            foreach (string field in new[] { "bus", "spatial", "reverbSendDb", "attenuation", "gainDb", "pitchSemitones" })
                fields.Add(StudioAssets.Field(_serialized, field, ObjectNames.NicifyVariableName(field)));
            if (node is KlangSampleNode { clip: { } clip }) _inspector.Add(new StoragePanel(Asset, clip));
            _inspector.Add(routing);
            _inspector.Add(new LimitsPanel(Asset, _serialized, Session.MixerAsset, () => Edited(false)));
            _inspector.Add(new ModulatorPanel(Asset, () => Edited(false)));

            VisualElement curves = Ui.Panel("Parameters", out VisualElement list);
            list.Add(StudioAssets.Field(_serialized, "parameters", "Curves"));
            _inspector.Add(curves);
            _inspector.Add(new DefinitionsPanel(Asset, () => Edited(false)));
            _inspector.contentContainer.SetEnabled(!Session.IsRemote);
        }

        // ---- audition ----

        public override bool Audition() => Play(0);
        public void PlayLayer(int nodeId) => Play(nodeId);
        private void Reroll() { _seed++; Play(0); }

        private bool Play(int layer)
        {
            if (Asset == null) return false;
            bool saved = _compare.IsOn && _saved != null;
            KlangResult<KlangHandle> result = Session.PlayEvent(saved ? _saved! : Asset, _parameters.Values, layer, _seed);
            _message.text = result.IsOk ? "" : result.Error switch
            {
                KlangError.UnknownEvent => Session.UsesPreview ? "Give the event a key first" : "This event is not in the loaded bank",
                KlangError.InvalidId => "Give the event a key first",
                KlangError.PlatformNotSupported when Session.IsRemote => Remote,
                KlangError.AssetNotBaked => "Nothing to play: add a clip or a synth, or fix the errors that the Console lists",
                _ => result.Error.ToString(),
            };
            return result.IsOk;
        }

        /// <summary>B is the file on disk. Its gain is matched to A, so the louder version does not win by itself.</summary>
        private void ToggleCompare()
        {
            if (Asset == null) return;
            _compare.IsOn = !_compare.IsOn;
            _saved = null;
            if (_compare.IsOn)
            {
                foreach (UnityEngine.Object item in UnityEditorInternal.InternalEditorUtility.LoadSerializedFileAndForget(AssetDatabase.GetAssetPath(Asset)))
                    if (item is KlangEventSO saved) _saved = saved;
                if (_saved == null) { _compare.IsOn = false; _message.text = "The event has not been saved yet"; return; }
                _saved.hideFlags = HideFlags.HideAndDontSave;
                float a = RtpcPanel.Render(Asset, _parameters.Values).Lufs, b = RtpcPanel.Render(_saved, _parameters.Values).Lufs;
                float match = a > -100f && b > -100f ? Mathf.Clamp(a - b, -24f, 24f) : 0f;
                _saved.gainDb = new KlangRange(_saved.gainDb.min + match, _saved.gainDb.max + match);
            }
            Session.StopAll();
            Play(0);
            _message.text = _compare.IsOn ? "B: saved file" : "A: edited";
        }

        public override void Tick(double now)
        {
            _parameters.Tick(now);
            foreach (EventNodeRow row in _nodeRows)
                if (row.Visual.Parameter is { } parameter) row.Visual.Live = _parameters.Live(parameter);
        }
    }
}
