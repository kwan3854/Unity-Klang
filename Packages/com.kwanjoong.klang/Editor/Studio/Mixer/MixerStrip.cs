#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>One bus: its rack at a glance, meter, fader, mute and solo.</summary>
    internal sealed class MixerStrip : VisualElement
    {
        private const int ShownSlots = 3;
        private readonly StudioSession _session;
        private readonly Label _gain, _lufs, _name;
        private readonly Button _clip;
        private readonly StudioButton _mute;
        private readonly StudioButton? _solo;
        private readonly VisualElement _rack = new VisualElement().Class("klang-strip__rack");
        private readonly Action<KlangBusKind, int> _toggleSlot;
        private MeterBallistics _left, _right;

        public MixerStrip(StudioSession session, KlangBusKind id, Action<KlangBusKind> select, Action<KlangBusKind, float> gain, Action<KlangBusKind, int> toggleSlot)
        {
            _session = session;
            _toggleSlot = toggleSlot;
            Id = id;
            name = "strip-" + (int)id;
            this.Class("klang-strip");
            EnableInClassList("klang-strip--master", id == KlangBusKind.Master);
            _name = Ui.Text("", "klang-strip__name");
            _clip = new Button(ResetClip) { text = "CLIP", tooltip = "Lights when a peak reached 0 dBFS. Click to reset" };
            _clip.ClearClassList();
            _clip.AddToClassList("klang-strip__clip");
            Fader = new Fader();
            Fader.Changed += db => { gain(id, db); ShowGain(db); };
            MeterSlot = new VisualElement { tooltip = "Solid: RMS. Light: peak, with a 1.5 s hold line. Thin bar at the right: gain reduction", name = "meter" }.Class("klang-strip__meter");
            _gain = Ui.Number("", "klang-strip__gain");
            _lufs = Ui.Number("", "klang-strip__lufs");
            _lufs.tooltip = "Momentary loudness";
            _mute = new StudioButton(null, "M", "Mute, for listening only: not saved", () => session.SetMute(id, !session.IsMuted(id)), "klang-button--mute") { name = "mute" }.Class("klang-button--small");
            VisualElement buttons = new VisualElement().Class("klang-strip__buttons").With(_mute);
            if (id != KlangBusKind.Master)
                buttons.Add(_solo = new StudioButton(null, "S", "Solo, for listening only: not saved", () => session.SetSolo(id, !session.IsSoloed(id)), "klang-button--solo") { name = "solo" }.Class("klang-button--small"));
            this.With(_name, _rack, _clip, new VisualElement().Class("klang-strip__body").With(MeterSlot, Fader), _gain, _lufs, buttons);
            RegisterCallback<PointerDownEvent>(_ => select(id), TrickleDown.TrickleDown);
            RegisterCallback<FocusInEvent>(_ => select(id));
        }

        public KlangBusKind Id { get; }
        public Fader Fader { get; }
        public VisualElement MeterSlot { get; }
        public ref readonly MeterBallistics Left => ref _left;
        public ref readonly MeterBallistics Right => ref _right;
        public float ReductionDb { get; private set; }
        public bool Clipped => _left.Clipped || _right.Clipped;
        public KlangBusMeter Meter { get; private set; }

        /// <summary>Reads the asset again: name, gain and rack.</summary>
        public void Show(KlangMixerSO? mixer)
        {
            KlangMixerSO.Bus? bus = MixerGraph.Find(mixer, Id);
            _name.text = bus != null ? MixerGraph.DisplayName(bus) : MixerGraph.DisplayName(Id);
            Fader.SetWithoutNotify(bus?.gainDb ?? 0f);
            Fader.SetEnabled(bus != null);
            ShowGain(bus?.gainDb ?? 0f);
            _rack.Clear();
            IReadOnlyList<KlangDsp?> rack = bus != null ? bus.rack : (IReadOnlyList<KlangDsp?>)Array.Empty<KlangDsp?>();
            int room = Id == KlangBusKind.Master ? ShownSlots - 1 : ShownSlots, shown = rack.Count > room ? room - 1 : rack.Count;
            for (int i = 0; i < shown; i++)
            {
                int index = i;
                var lamp = new VisualElement().Class("klang-slot__lamp");
                VisualElement slot = new VisualElement { tooltip = "Click the lamp to bypass" }.Class("klang-slot").With(Ui.Text(DspKinds.ShortName(rack[i])), lamp);
                slot.EnableInClassList("klang-slot--off", rack[i]?.bypass ?? true);
                lamp.RegisterCallback<PointerDownEvent>(e => { _toggleSlot(Id, index); e.StopPropagation(); });
                _rack.Add(slot);
            }
            if (shown < rack.Count) _rack.Add(new VisualElement().Class("klang-slot").With(Ui.Text("+" + (rack.Count - shown) + " more")));
            if (Id == KlangBusKind.Master) _rack.Add(new VisualElement { tooltip = "The master always ends in a true-peak limiter at -0.3 dBTP. It cannot be removed" }.Class("klang-slot").With(Ui.Text("Limiter -0.3"), new VisualElement().Class("klang-slot__lamp")));
            ShowState(mixer);
        }

        public void ShowState(KlangMixerSO? mixer)
        {
            _mute.IsOn = _session.IsMuted(Id);
            if (_solo != null) _solo.IsOn = _session.IsSoloed(Id);
            EnableInClassList("klang-strip--silent", !_session.IsAudible(Id));
        }

        private void ShowGain(float db) => _gain.Set(MixerGraph.Format(db));

        public void Feed(in KlangBusMeter meter, double now)
        {
            Meter = meter;
            _left.Feed(meter.PeakL, meter.RmsL, now);
            _right.Feed(meter.PeakR, meter.RmsR, now);
            ReductionDb = float.IsNaN(meter.GainReductionDb) ? 0f : meter.GainReductionDb;
            _clip.EnableInClassList("klang-on", Clipped);
        }

        public void ShowLoudness() => _lufs.Set(Meter.LufsMomentary > -70f && Meter.LufsMomentary < 0f ? Meter.LufsMomentary.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture) + " LUFS" : "- LUFS");
        private void ResetClip() { _left.ResetClip(); _right.ResetClip(); _clip.EnableInClassList("klang-on", false); }
    }
}
