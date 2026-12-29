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
    /// <summary>What a row asks its tab to do.</summary>
    internal interface IEventEditor
    {
        KlangEventSO? Asset { get; }
        void Select(int nodeId);
        void PlayLayer(int nodeId);
        /// <summary>A value changed: redraw. A changed structure rebuilds the rows.</summary>
        void Edited(bool structure);
        void ShowMenu(int nodeId, VisualElement anchor);
        void DropClips(int nodeId, List<AudioClip> clips);
    }

    /// <summary>One layer: what it is, what it sounds like, its place in the parent, and its gain, pitch and delay.</summary>
    internal sealed class EventNodeRow : VisualElement
    {
        private readonly IEventEditor _editor;
        private readonly KlangEventSO _asset;
        private readonly Label _label, _kind;
        private readonly ValueBar _gain, _pitch;
        private readonly ValueBar? _delay, _share;
        private readonly TextField? _value;
        private readonly bool _isRandom;

        public EventNodeRow(IEventEditor editor, KlangEventSO asset, EventGraph.Row row)
        {
            _editor = editor; _asset = asset; NodeId = row.Node.id;
            KlangNode node = row.Node;
            focusable = true;
            this.Class("klang-node");
            for (int i = 0; i < row.Depth; i++) Add(new IndentGuide(i == row.Depth - 1));

            _label = Ui.Text("", "klang-node__label");
            _kind = Ui.Text("", "klang-node__kind");
            VisualElement chip = new VisualElement().Class("klang-node__chip").With(new StudioIcon(IconOf(node)));
            chip.EnableInClassList("klang-node__chip--source", !EventGraph.IsContainer(node));
            VisualElement name = new VisualElement().Class("klang-node__name").With(chip, Ui.Column(_label, _kind).Class("klang-grow"));
            // The name column gives way to the indent, so the columns to its right stay aligned.
            name.style.marginRight = -14f * row.Depth;
            Visual = new NodeVisual(asset, node);
            Visual.style.marginLeft = 6f + 14f * row.Depth;
            name.style.paddingRight = 0f;
            this.With(name, Visual);

            VisualElement inParent = new VisualElement().Class("klang-node__parent");
            switch (row.Parent)
            {
                case KlangRandomNode _:
                    _isRandom = true;
                    _share = new ValueBar("", 0f, 4f, 1f, _ => Units.Percent(Share()), compact: true) { tooltip = "Share before repeat protection. Set Avoid Repeats to 0 for these exact odds." };
                    _share.Changed += v => Set("weights", 1f, v);
                    inParent.Add(_share);
                    break;
                case KlangBlendNode { positions: { Count: > 0 } }:
                    _share = new ValueBar("", 0f, 1f, 0f, static v => "at " + Units.Plain(v), compact: true) { tooltip = "Parameter value where this layer is loudest" };
                    _share.Changed += v => Set("positions", 0f, v);
                    inParent.Add(_share);
                    break;
                case KlangSwitchNode choice:
                    _value = new TextField { isDelayed = true, tooltip = "Plays when switch '" + choice.group + "' has this value" };
                    _value.RegisterValueChangedCallback(e => SetSwitchValue(e.newValue));
                    inParent.Add(_value);
                    break;
                case KlangShuffleNode _: inParent.Add(new Label("once a round") { tooltip = "Every layer plays once before any plays again" }.Class("klang-dim")); break;
                case KlangSequenceNode _: inParent.Add(Ui.Text("step " + (row.Index + 1), "klang-dim")); break;
                case KlangBlendNode _: inParent.Add(Ui.Text("always", "klang-dim")); break;
                case KlangTimelineNode _: inParent.Add(Ui.Text("clip " + (row.Index + 1), "klang-dim")); break;
                default: inParent.Add(Ui.Text("root", "klang-dim")); break;
            }
            Add(inParent);

            _gain = new ValueBar("", -60f, 12f, 0f, Units.Decibels, 0f, compact: true) { tooltip = "Gain of this layer. Drag, double-click for 0 dB, Enter to type" }.Class("klang-node__gain");
            _gain.Changed += v => { if (StudioAssets.Set(_asset, Path() + ".gainDb", v)) _editor.Edited(false); };
            _pitch = new ValueBar("", -24f, 24f, 0f, Units.Semitones, 0f, compact: true) { tooltip = "Pitch offset of this layer. Saved as a flat PitchSemitones curve for this node" }.Class("klang-node__pitch");
            _pitch.Changed += v => { EventGraph.SetPitch(_asset, NodeId, v); _editor.Edited(false); };
            this.With(_gain, _pitch);

            if (EventGraph.TryGetDelay(asset, NodeId, out _))
            {
                _delay = new ValueBar("", 0f, 4f, 0f, Units.Seconds, compact: true) { tooltip = "Start time inside the Timeline" }.Class("klang-node__delay");
                _delay.Changed += v => { EventGraph.SetDelay(_asset, NodeId, v); _editor.Edited(false); };
                Add(_delay);
            }
            else
                Add(new StudioButton(null, "delay", "Only a Timeline can delay a layer. Click to put this one into a Timeline", () => { EventGraph.SetDelay(_asset, NodeId, 0.1f); _editor.Edited(true); }, "klang-button--quiet").Class("klang-node__delay", "klang-dim"));

            var more = new StudioButton(Icon.More, "", "Add, duplicate, move or delete", () => { }, "klang-button--quiet");
            more.clicked += () => _editor.ShowMenu(NodeId, more);
            Add(new VisualElement().Class("klang-node__tools").With(new StudioButton(Icon.Play, "", "Play only this layer", () => _editor.PlayLayer(NodeId), "klang-button--quiet"), more));

            RegisterCallback<PointerDownEvent>(_ => _editor.Select(NodeId), TrickleDown.TrickleDown);
            RegisterCallback<FocusInEvent>(_ => _editor.Select(NodeId));
            RegisterCallback<KeyDownEvent>(OnKey);
            RegisterCallback<ContextClickEvent>(e => { _editor.ShowMenu(NodeId, more); e.StopPropagation(); });
            ClipDrop.Register(this, clips => _editor.DropClips(NodeId, clips));
            Sync();
        }

        public int NodeId { get; }
        public NodeVisual Visual { get; }

        private KlangNode? Node => EventGraph.Find(_asset, NodeId);
        private string Path() => PathOf(_asset, NodeId);
        public static string PathOf(KlangEventSO asset, int id) => "nodes.Array.data[" + asset.nodes.FindIndex(n => n != null && n.id == id) + "]";

        /// <summary>Reads everything from the asset again.</summary>
        public void Sync()
        {
            if (!(Node is { } node)) return;
            _label.Set(string.IsNullOrEmpty(node.label) ? EventGraph.KindName(node.GetType()) : node.label);
            _kind.Set(Describe(node));
            _gain.SetWithoutNotify(node.gainDb);
            _pitch.SetWithoutNotify(EventGraph.PitchOf(_asset, NodeId));
            if (_delay != null && EventGraph.TryGetDelay(_asset, NodeId, out float delay)) _delay.SetWithoutNotify(delay);
            KlangNode? parent = EventGraph.ParentOf(_asset, NodeId, out int index);
            if (_share != null && parent != null)
            {
                float value = parent is KlangRandomNode r ? index < r.weights.Count ? r.weights[index] : 1f : parent is KlangBlendNode b && index < b.positions.Count ? b.positions[index] : 0f;
                _share.SetWithoutNotify(value + (_isRandom ? 1e-7f : 0f)); // The shown share also depends on the siblings.
                _share.SetWithoutNotify(value);
            }
            if (_value != null && parent is KlangSwitchNode s) _value.SetValueWithoutNotify(index < s.values.Count ? s.values[index] : "");
            Visual.MarkDirtyRepaint();
        }

        private float Share()
        {
            if (!(EventGraph.ParentOf(_asset, NodeId, out int index) is KlangRandomNode random)) return 0f;
            float total = 0f, own = 0f;
            for (int i = 0; i < random.children.Count; i++)
            {
                float weight = i < random.weights.Count ? Mathf.Max(0f, random.weights[i]) : 1f;
                total += weight;
                if (i == index) own = weight;
            }
            return total > 0f ? own / total : 0f;
        }

        private void Set(string list, float fill, float value)
        {
            if (!(EventGraph.ParentOf(_asset, NodeId, out int index) is { } parent)) return;
            string path = PathOf(_asset, parent.id) + "." + list;
            using (var serialized = new SerializedObject(_asset))
            {
                SerializedProperty property = serialized.FindProperty(path);
                while (property.arraySize <= index) { property.arraySize++; property.GetArrayElementAtIndex(property.arraySize - 1).floatValue = fill; }
                property.GetArrayElementAtIndex(index).floatValue = value;
                serialized.ApplyModifiedProperties();
            }
            _editor.Edited(false);
        }

        private void SetSwitchValue(string value)
        {
            if (EventGraph.ParentOf(_asset, NodeId, out int index) is KlangSwitchNode parent)
                EventGraph.Edit(_asset, "Switch Value", () => { while (parent.values.Count <= index) parent.values.Add(""); parent.values[index] = value; });
            _editor.Edited(false);
        }

        private void OnKey(KeyDownEvent e)
        {
            if (!ReferenceEquals(e.target, this)) return;
            if (e.keyCode == KeyCode.DownArrow || e.keyCode == KeyCode.UpArrow)
            {
                int by = e.keyCode == KeyCode.DownArrow ? 1 : -1;
                if (e.altKey) { if (EventGraph.Move(_asset, NodeId, by)) _editor.Edited(true); }
                else if (parent != null && parent.IndexOf(this) + by is int next && next >= 0 && next < parent.childCount) parent[next].Focus();
            }
            else if (e.keyCode == KeyCode.Delete || e.keyCode == KeyCode.Backspace) { EventGraph.Remove(_asset, NodeId); _editor.Edited(true); }
            else if (e.keyCode == KeyCode.Return) _editor.PlayLayer(NodeId);
            else return;
            e.StopPropagation();
        }

        private static string Describe(KlangNode node) => node switch
        {
            KlangSampleNode s => s.clip != null ? s.clip.name + (s.loop ? "  loop" : "") : "No clip",
            KlangRandomNode r => "Random, " + Count(r.children.Count, "layer") + (r.avoidRepeats > 0 ? ", avoids last " + r.avoidRepeats : ""),
            KlangShuffleNode u => "Shuffle, " + Count(u.children.Count, "layer") + (u.sharedByAllEmitters ? "" : ", per emitter"),
            KlangSequenceNode q => "Sequence, " + Count(q.children.Count, "step"),
            KlangSwitchNode w => "Switch on " + w.group,
            KlangBlendNode b => b.positions.Count > 0 ? "Blend by " + b.parameter + (b.linear ? ", linear" : "") : "Layers, all together",
            KlangTimelineNode t => "Timeline, " + Count(t.clips.Count, "clip"),
            KlangModalSynthNode m => m.striker + " on " + m.target + ", " + (m.modes.Count > 0 ? m.modes.Count + " own modes" : "8 modes"),
            KlangContinuousSynthNode c => ObjectNames.NicifyVariableName(c.model.ToString()) + (c.model <= KlangContinuousSynthNode.Model.RopeCreak ? " on " + c.body : ""),
            _ => "",
        };

        private static string Count(int n, string noun) => n + " " + noun + (n == 1 ? "" : "s");

        public static Icon IconOf(KlangNode node) => IconOf(node.GetType());
        public static Icon IconOf(Type type) => Enum.TryParse(type.Name.Replace("Klang", "").Replace("Node", ""), out Icon icon) ? icon : Icon.Unknown;

        /// <summary>The tree line in front of an indented row.</summary>
        private sealed class IndentGuide : StudioCanvas
        {
            private readonly bool _elbow;
            public IndentGuide(bool elbow) { _elbow = elbow; pickingMode = PickingMode.Ignore; AddToClassList("klang-indent"); }

            protected override void Draw(MeshGenerationContext context, Rect area)
            {
                Painter2D p = context.painter2D;
                p.Line(new Vector2(area.xMin + 7f, area.yMin), new Vector2(area.xMin + 7f, _elbow ? area.center.y : area.yMax), Palette.Faint);
                if (_elbow) p.Line(new Vector2(area.xMin + 7f, area.center.y), new Vector2(area.xMax, area.center.y), Palette.Faint);
            }
        }
    }

    /// <summary>Lets an element take audio clips from the Project window.</summary>
    internal static class ClipDrop
    {
        public static void Register(VisualElement target, Action<List<AudioClip>> dropped)
        {
            target.RegisterCallback<DragUpdatedEvent>(e =>
            {
                if (Clips().Count == 0) return;
                DragAndDrop.visualMode = DragAndDropVisualMode.Copy;
                target.AddToClassList("klang-drop--over");
                e.StopPropagation();
            });
            target.RegisterCallback<DragLeaveEvent>(_ => target.RemoveFromClassList("klang-drop--over"));
            target.RegisterCallback<DragExitedEvent>(_ => target.RemoveFromClassList("klang-drop--over"));
            target.RegisterCallback<DragPerformEvent>(e =>
            {
                List<AudioClip> clips = Clips();
                if (clips.Count == 0) return;
                DragAndDrop.AcceptDrag();
                dropped(clips);
                e.StopPropagation();
            });
        }

        private static List<AudioClip> Clips()
        {
            var clips = new List<AudioClip>();
            foreach (UnityEngine.Object item in DragAndDrop.objectReferences) if (item is AudioClip clip) clips.Add(clip);
            return clips;
        }
    }
}
