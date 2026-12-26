#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Tab 3: buses with faders and meters, the rack of the selected bus, snapshots, ducking, HDR and voice groups.</summary>
    internal sealed class MixerTab : StudioTab, IDisposable
    {
        private readonly AssetPicker<KlangMixerSO> _picker;
        private readonly StudioButton _defaults, _addBus;
        private readonly ScrollView _scroll = new ScrollView(ScrollViewMode.Horizontal).Class("klang-strips");
        private readonly VisualElement _row = new VisualElement().Class("klang-strips__content"), _rack = new VisualElement().Class("klang-rack");
        private readonly List<MixerStrip> _strips = new List<MixerStrip>();
        private readonly List<DspCard> _cards = new List<DspCard>();
        private readonly MeterBridge _bridge;
        private readonly MixerSide _side;
        private readonly Dictionary<KlangBusKind, float> _sent = new Dictionary<KlangBusKind, float>();
        private KlangBusKind _selected = KlangBusKind.Foley;
        private double _nextText;
        private bool _idle;

        public MixerTab(StudioSession session, StudioState state) : base(session, state)
        {
            _picker = new AssetPicker<KlangMixerSO>("Mixer", Open, static () => StudioAssets.Create<KlangMixerSO>("Main Mixer", MixerGraph.AddDefaultBuses));
            _defaults = new StudioButton(Icon.Mixer, "Add default buses", "Music, SFX, Foley, Voice, Ambience, reverb and delay sends", () => { if (Mixer != null) { MixerGraph.AddDefaultBuses(Mixer); Refresh(); } }) { name = "default-buses" };
            _addBus = new StudioButton(Icon.Plus, "Bus", "Add a bus of your own", AddBus) { name = "add-bus" };
            _picker.With(_defaults, _addBus);
            _bridge = new MeterBridge(_strips);
            _side = new MixerSide(session);
            _scroll.Add(_row);
            _scroll.contentContainer.style.flexGrow = 1;
            this.With(_picker, new VisualElement().Class("klang-mixer").With(new VisualElement().Class("klang-mixer__main").With(_scroll, _rack), _side));
            session.MixChanged += ShowStates;
            session.Link.Overrides.Changed += ShowOverrides;
            Refresh();
        }

        /// <summary>The open mixer, or the copy that takes the changes of a connected game.</summary>
        public KlangMixerSO? Mixer => Session.IsRemote ? Session.MixerAsset : State.mixer;
        /// <summary>The master meter of the last tick: the top bar shows the same frame.</summary>
        public KlangBusMeter Master { get; private set; }
        public IReadOnlyList<MixerStrip> Strips => _strips;
        public IReadOnlyList<DspCard> Cards => _cards;
        public MixerSide Side => _side;
        public KlangBusKind Selected => _selected;

        public void Dispose() { Session.MixChanged -= ShowStates; Session.Link.Overrides.Changed -= ShowOverrides; _side.Release(); }

        public void Open(KlangMixerSO? mixer) { State.mixer = mixer; _sent.Clear(); Session.SetMixer(mixer); Refresh(); }

        public override void Refresh()
        {
            _picker.SetWithoutNotify(Session.IsRemote ? Session.Link.Overrides.Original : Mixer);
            _picker.SetEnabled(!Session.IsRemote);
            if (Session.MixerAsset != Mixer) Session.SetMixer(Mixer);
            BuildStrips();
            BuildRack();
            _side.Rebuild();
            // Undo changes the asset without going through a fader, so the engine has to hear about it here.
            foreach (MixerStrip strip in _strips)
                if (_sent.TryGetValue(strip.Id, out float db) && db != strip.Fader.Db) Send(strip.Id);
            ShowOverrides();
        }

        /// <summary>Marks what the connected game has and the asset does not.</summary>
        private void ShowOverrides()
        {
            StudioOverrides overrides = Session.Link.Overrides;
            KlangMixerSO? mixer = Mixer;
            foreach (MixerStrip strip in _strips) strip.EnableInClassList("klang-override", Session.IsRemote && MixerGraph.Find(mixer, strip.Id) != null && overrides.Touches(BusPath(strip.Id) + "."));
            foreach (DspCard card in _cards) card.EnableInClassList("klang-override", Session.IsRemote && overrides.Touches(card.Path + "."));
            _side.ShowOverrides(Session.IsRemote ? overrides : null);
        }

        private void Send(KlangBusKind bus) { _sent[bus] = MixerGraph.Find(Mixer, bus)?.gainDb ?? 0f; Session.SendBusGain(bus); }

        // ---- strips ----

        private void BuildStrips()
        {
            List<KlangBusKind> ids = MixerGraph.BusIds(Mixer);
            ids.Remove(KlangBusKind.Master);
            ids.Add(KlangBusKind.Master);
            if (!ids.Contains(_selected)) _selected = KlangBusKind.Master;
            bool same = _strips.Count == ids.Count;
            for (int i = 0; same && i < ids.Count; i++) same = _strips[i].Id == ids[i];
            if (!same)
            {
                _strips.Clear();
                _row.Clear();
                foreach (KlangBusKind id in ids) { var strip = new MixerStrip(Session, id, Select, SetGain, ToggleSlot); _strips.Add(strip); _row.Add(strip); }
                _row.Add(_bridge);
            }
            foreach (MixerStrip strip in _strips) { strip.Show(Mixer); strip.EnableInClassList("klang-on", strip.Id == _selected); }
            bool missing = false;
            for (int i = 0; Mixer != null && i < (int)KlangBusKind.FirstCustom; i++) missing |= MixerGraph.Find(Mixer, (KlangBusKind)i) == null;
            _defaults.Show(missing && !Session.IsRemote);
            _addBus.SetEnabled(Mixer != null && !Session.IsRemote);
        }

        private void ShowStates() { foreach (MixerStrip strip in _strips) strip.ShowState(Mixer); }

        private void SetGain(KlangBusKind bus, float db) { if (Mixer != null) StudioAssets.Set(Mixer, BusPath(bus) + ".gainDb", db); Send(bus); }

        private void ToggleSlot(KlangBusKind bus, int slot)
        {
            if (!(MixerGraph.Find(Mixer, bus) is { } b) || b.rack[slot] == null) return;
            StudioAssets.Set(Mixer!, BusPath(bus) + ".rack.Array.data[" + slot + "].bypass", !b.rack[slot].bypass);
            _strips.Find(s => s.Id == bus)?.Show(Mixer);
            if (bus == _selected) BuildRack();
        }

        private string BusPath(KlangBusKind bus) => "buses.Array.data[" + Mixer!.buses.FindIndex(b => b.id == bus) + "]";

        public void Select(KlangBusKind bus)
        {
            if (_selected == bus) return;
            _selected = bus;
            foreach (MixerStrip strip in _strips) strip.EnableInClassList("klang-on", strip.Id == bus);
            BuildRack();
        }

        private void AddBus()
        {
            if (Mixer == null) return;
            for (int id = (int)KlangBusKind.FirstCustom; id < PreviewEngine.BusCount; id++)
            {
                if (MixerGraph.Find(Mixer, (KlangBusKind)id) != null) continue;
                EventGraph.Edit(Mixer, "Add Bus", () => Mixer.buses.Add(new KlangMixerSO.Bus { id = (KlangBusKind)id, name = "Bus " + id, parent = KlangBusKind.Sfx }));
                _selected = (KlangBusKind)id;
                Refresh();
                return;
            }
        }

        // ---- rack ----

        private void BuildRack()
        {
            _rack.Clear();
            _cards.Clear();
            KlangMixerSO? mixer = Mixer;
            if (mixer == null || !(MixerGraph.Find(mixer, _selected) is { } bus))
            {
                _rack.Add(Ui.Empty(Icon.Mixer, mixer == null ? "No mixer open" : "This bus is not in the mixer asset", mixer == null ? "The strips above show the built-in buses. Create a mixer to set levels and add effects." : "Add the default buses to give it a fader and a rack.",
                    mixer == null ? new StudioButton(Icon.Plus, "New mixer", "Create a mixer with the default buses", () => Open(StudioAssets.Create<KlangMixerSO>("Main Mixer", MixerGraph.AddDefaultBuses)), "klang-button--primary") { name = "new-mixer" } : null));
                return;
            }

            bool isMaster = bus.id == KlangBusKind.Master, isFixed = Session.IsRemote;
            string path = BusPath(bus.id);
            var name = new TextField { value = MixerGraph.DisplayName(bus), isDelayed = true, tooltip = isFixed ? Fixed : "Bus name" };
            name.SetEnabled(!isFixed);
            name.AddToClassList("klang-rack__name");
            name.RegisterValueChangedCallback(e => { StudioAssets.Set(mixer, path + ".name", e.newValue); Refresh(); });
            var send = new ValueBar("Reverb send", -80f, 12f, -80f, Units.Decibels) { name = "send", tooltip = "How much of this bus goes to the room reverb" };
            send.SetWithoutNotify(bus.reverbSendDb);
            send.AddToClassList("klang-rack__send");
            send.Changed += v => StudioAssets.Set(mixer, path + ".reverbSendDb", v);
            StudioButton? add = null;
            add = new StudioButton(Icon.Plus, "Effect", "Add an effect to the end of the chain (up to " + DspKinds.MaxSlots + ")", () =>
            {
                var menu = new GenericMenu();
                foreach ((string title, Func<KlangDsp> create) in DspKinds.All) menu.AddItem(new GUIContent(title), false, () => AddEffect(create()));
                menu.DropDown(add!.worldBound);
            }) { name = "add-effect" };
            add.SetEnabled(bus.rack.Count < DspKinds.MaxSlots && !isFixed);
            if (isFixed) add.tooltip = Fixed;
            VisualElement head = new VisualElement().Class("klang-panel__header").With(Ui.Text("Rack", "klang-panel__title", "klang-rack__title"), name, isMaster ? null : ParentField(mixer, bus, path), Ui.Spacer(),
                isMaster || bus.id == KlangBusKind.ReverbSend ? null : send, bus.id < KlangBusKind.FirstCustom || isFixed ? null : new StudioButton(Icon.Remove, "Bus", "Remove this bus", () => { EventGraph.Edit(mixer, "Remove Bus", () => mixer.buses.Remove(bus)); Refresh(); }, "klang-button--quiet"), add);
            var cards = new ScrollView(ScrollViewMode.Horizontal).Class("klang-grow");
            VisualElement strip = new VisualElement().Class("klang-rack__cards");
            cards.Add(strip);
            for (int i = 0; i < bus.rack.Count; i++)
            {
                if (bus.rack[i] == null) continue;
                int slot = i;
                var card = new DspCard(mixer, bus.rack[i], path + ".rack.Array.data[" + i + "]", static () => { }, RebuildBus, by => MoveEffect(slot, by), isFixed);
                _cards.Add(card);
                strip.Add(card);
            }
            if (_cards.Count == 0) strip.Add(Ui.Text("No effects on this bus. Add one with + Effect.", "klang-dim").Class("klang-panel__body"));
            _rack.With(head, cards);
            ShowOverrides();
        }

        internal const string Fixed = "The connected game cannot change its buses and effects, only their values. Disconnect to change this";

        private VisualElement ParentField(KlangMixerSO mixer, KlangMixerSO.Bus bus, string path)
        {
            var choices = new List<KlangBusKind>();
            foreach (KlangMixerSO.Bus other in mixer.buses) if (other.id != bus.id) choices.Add(other.id);
            if (!choices.Contains(bus.parent)) choices.Insert(0, bus.parent);
            string Name(KlangBusKind id) => "into " + (MixerGraph.Find(mixer, id) is { } b ? MixerGraph.DisplayName(b) : MixerGraph.DisplayName(id));
            var field = new PopupField<KlangBusKind>(choices, bus.parent, Name, Name) { tooltip = Session.IsRemote ? Fixed : "Where this bus goes" };
            field.SetEnabled(!Session.IsRemote);
            field.RegisterValueChangedCallback(e => StudioAssets.Set(mixer, path + ".parent", (int)e.newValue));
            return field;
        }

        private void RebuildBus() { _strips.Find(s => s.Id == _selected)?.Show(Mixer); BuildRack(); }

        public void AddEffect(KlangDsp effect)
        {
            if (!(MixerGraph.Find(Mixer, _selected) is { } bus) || bus.rack.Count >= DspKinds.MaxSlots) return;
            EventGraph.Edit(Mixer!, "Add " + DspKinds.Name(effect), () => bus.rack.Add(effect));
            RebuildBus();
        }

        private void MoveEffect(int slot, int by)
        {
            KlangMixerSO.Bus bus = MixerGraph.Find(Mixer, _selected)!;
            int to = slot + by;
            if (by != 0 && (to < 0 || to >= bus.rack.Count)) return;
            EventGraph.Edit(Mixer!, by == 0 ? "Remove Effect" : "Move Effect", () => { KlangDsp effect = bus.rack[slot]; bus.rack.RemoveAt(slot); if (by != 0) bus.rack.Insert(to, effect); });
            RebuildBus();
        }

        // ---- live ----

        /// <summary>Space plays what the project has open, through this mixer: the music track, or a strike.</summary>
        public override bool Audition()
        {
            if (State.track != null && State.track.segments.Count > 0 && Session.PlayTrack(State.track).IsOk) return true;
            return Session.Strike(State.matrix, new KlangImpact((KlangMaterialKind)State.striker, (KlangMaterialKind)State.target, Vector3.zero, State.strikeSpeed, PreviewMaterial.Of((KlangMaterialKind)State.target).ReferenceMassKg)).IsOk;
        }

        public override void Tick(double now)
        {
            IKlangMixer? source = Session.Mixer;
            bool idle = true;
            foreach (MixerStrip strip in _strips)
            {
                KlangBusMeter meter = default;
                source?.TryReadMeter(strip.Id, out meter);
                strip.Feed(meter, now);
                idle &= strip.Left.IsSilent && strip.Right.IsSilent && strip.ReductionDb < 0.01f;
                if (strip.Id == KlangBusKind.Master) Master = meter;
            }
            if (!idle || !_idle) _bridge.MarkDirtyRepaint();
            _idle = idle;
            if (_strips.Find(s => s.Id == _selected) is { } selected)
                foreach (DspCard card in _cards) card.Feed(PreviewMath.ToDb(Mathf.Max(selected.Meter.RmsL, selected.Meter.RmsR)), selected.Meter.GainReductionDb);
            _side.Tick(now, id => _strips.Find(s => s.Id == id)?.Meter ?? default);
            if (now < _nextText) return;
            _nextText = now + 0.15; // Text at 60 Hz is unreadable.
            foreach (MixerStrip strip in _strips) strip.ShowLoudness();
        }
    }
}
