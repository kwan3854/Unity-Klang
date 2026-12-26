#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Live parameters. Every change goes to the sounding instance at once. A filled dot marks the parameters this event
    /// reacts to, and the line below shows what the curves make of the current values.
    /// </summary>
    internal sealed class RtpcPanel : VisualElement
    {
        private sealed class Parameter { public string Name = ""; public ValueBar Bar = null!; public VisualElement Dot = null!; }

        private readonly StudioSession _session;
        private readonly List<Parameter> _parameters = new List<Parameter>();
        private readonly VisualElement _grid = new VisualElement().Class("klang-rtpc__grid");
        private readonly Label _gain = Ui.Number(), _pitch = Ui.Number(), _filter = Ui.Number(), _send = Ui.Number(), _result = Ui.Number();
        private readonly RenderScope _scope = new RenderScope("The event with these parameters, rendered by the preview");
        private readonly int _builtIn;
        private KlangEventSO? _asset;
        private double _renderAt = -1;

        public RtpcPanel(StudioSession session)
        {
            _session = session;
            this.Class("klang-rtpc");
            Row("Velocity", "Velocity", 0f, 1f, 0.6f, Units.Plain, "Strength of the hit, 0 to 1. 1 is a contact at 6 m/s");
            Row("Mass", "MassKg", 0.02f, 100f, 1f, Units.Mass, "Mass that rings. Heavier sounds lower. 'auto' uses the reference mass of each material", logarithmic: true).AutoText = "auto";
            Row("Wetness", "Wetness", 0f, 1f, 0f, Units.Plain, "0 is dry, 1 is under water. Wet parts ring shorter and duller");
            Row("Tension", "Tension", 0f, 1f, 0f, Units.Plain, "Rope or friction tension: stick-slip rate and squeal");
            Row("RoomSize", "RoomSize", 1f, 500f, 35f, Units.Area, "Floor area of the room, for events that react to it with a curve", logarithmic: true);
            Row("Chaos", "Chaos", 0f, 1f, 0f, Units.Plain, "A free parameter for this project. It does what its curves say");
            foreach (Parameter p in _parameters) if (p.Bar.AutoText != null) p.Bar.IsAuto = true;
            _builtIn = _parameters.Count;

            this.With(Ui.Row(Ui.Text("Live parameters", "klang-panel__title"), Ui.Text("    double-click resets, Shift for small steps", "klang-caption"), Ui.Spacer(),
                    new StudioButton(null, "Reset", "All parameters back to their defaults", ResetAll, "klang-button--quiet")), _grid,
                new VisualElement().Class("klang-readout").With(Item("Gain", _gain), Item("Pitch", _pitch), Item("Filter", _filter), Item("Reverb send", _send), _scope, _result));
        }

        private static VisualElement Item(string caption, Label value) => new VisualElement().Class("klang-readout__item").With(Ui.Text(caption, "klang-caption"), value);

        /// <summary>The values a new instance starts with. A parameter on "auto" is left out.</summary>
        public Dictionary<string, float> Values
        {
            get
            {
                var values = new Dictionary<string, float>();
                foreach (Parameter p in _parameters) if (!p.Bar.IsAuto) values[p.Name] = p.Bar.Value;
                return values;
            }
        }

        public ValueBar? Bar(string name) => _parameters.Find(p => p.Name == name)?.Bar;

        private ValueBar Row(string name, string label, float min, float max, float value, Func<float, string> format, string tip, bool logarithmic = false)
        {
            var bar = new ValueBar(label, min, max, value, format, logarithmic: logarithmic) { name = "rtpc-" + name, tooltip = tip };
            var dot = new VisualElement().Class("klang-rtpc__dot");
            bar.Changed += v => { _session.SetParameter(name, v); Changed(); };
            bar.Cleared += () => { _session.Preview.ClearGlobalRtpc(KlangRtpcId.From(name)); Changed(); };
            _grid.Add(new VisualElement().Class("klang-rtpc__cell").With(dot, bar));
            _parameters.Add(new Parameter { Name = name, Bar = bar, Dot = dot });
            return bar;
        }

        public void ResetAll()
        {
            foreach (Parameter p in _parameters)
            {
                // A connected game keeps its own value of everything that was not moved here.
                if (_session.IsRemote && (p.Bar.IsAuto || p.Bar.Value == p.Bar.Default)) continue;
                p.Bar.SetWithoutNotify(p.Bar.Default);
                if (p.Bar.AutoText != null) { p.Bar.IsAuto = true; _session.Preview.ClearGlobalRtpc(KlangRtpcId.From(p.Name)); } else _session.SetParameter(p.Name, p.Bar.Default);
            }
            Changed();
        }

        /// <summary>Shows an event: marks the parameters it uses and adds sliders for its own ones.</summary>
        public void Show(KlangEventSO? asset)
        {
            _asset = asset;
            HashSet<string> used = asset != null ? EventGraph.UsedParameters(asset) : new HashSet<string>();
            for (int i = _parameters.Count - 1; i >= _builtIn; i--)
                if (!used.Contains(_parameters[i].Name)) { _grid.RemoveAt(i); _parameters.RemoveAt(i); }
            foreach (string name in used)
            {
                if (string.IsNullOrEmpty(name) || _parameters.Exists(p => p.Name == name)) continue;
                (float min, float max) = RangeOf(asset!, name);
                Row(name, name, min, max, min, Units.Plain, "Project parameter '" + name + "'");
            }
            foreach (Parameter p in _parameters)
            {
                bool isUsed = used.Contains(p.Name);
                p.Dot.EnableInClassList("klang-rtpc__dot--used", isUsed);
                p.Dot.tooltip = isUsed ? "This event reacts to " + p.Name : "Nothing in this event reacts to " + p.Name + " yet. Add a curve for it under Parameters";
            }
            Changed();
        }

        /// <summary>The defined range of a parameter, or else what the curves cover.</summary>
        public static (float, float) RangeOf(KlangEventSO asset, string name)
        {
            if (StudioBank.Parameters()?.parameters.Find(d => d != null && d.name == name) is { } defined && defined.max > defined.min) return (defined.min, defined.max);
            float min = 0f, max = 1f;
            foreach (KlangRtpcCurve c in asset.parameters)
                if (c.parameter == name && c.curve.length > 1) { min = Mathf.Min(min, c.curve[0].time); max = Mathf.Max(max, c.curve[c.curve.length - 1].time); }
            return (min, max);
        }

        /// <summary>Updates the figures now and the waveform a moment later, when the slider rests.</summary>
        public void Changed()
        {
            float gain = 0f, pitch = 0f, send = _asset != null ? _asset.reverbSendDb : -80f, low = 20000f, high = 0f;
            if (_asset != null)
                foreach (KlangRtpcCurve c in _asset.parameters)
                {
                    if (c.nodeId != 0) continue;
                    float y = c.curve.Evaluate(Bar(c.parameter)?.Value ?? 0f);
                    switch (c.target)
                    {
                        case KlangRtpcCurve.Target.GainDb: gain += y; break;
                        case KlangRtpcCurve.Target.PitchSemitones: pitch += y; break;
                        case KlangRtpcCurve.Target.ReverbSendDb: send += y; break;
                        case KlangRtpcCurve.Target.LowPassHz: low = y; break;
                        case KlangRtpcCurve.Target.HighPassHz: high = y; break;
                    }
                }
            _gain.Set(Units.Decibels(gain));
            _pitch.Set(Units.Semitones(pitch));
            _filter.Set(low < 19999f ? "< " + Units.Hertz(low) : high > 0f ? "> " + Units.Hertz(high) : "open");
            _send.Set(Units.Decibels(send));
            _renderAt = _session.Now + 0.15;
        }

        /// <summary>The live value for the blend marker in the rows.</summary>
        public float Live(string parameter) => Bar(parameter)?.Value ?? float.NaN;

        public void Tick(double now)
        {
            if (_renderAt < 0 || now < _renderAt) return;
            _renderAt = -1;
            if (_asset == null || _asset.nodes.Count == 0) { _scope.Peaks = null; _result.Set(""); return; }
            PreviewRender render = Render(_asset, Values);
            _scope.Peaks = render.Peaks;
            _result.Set(render.Summary);
        }

        /// <summary>Renders an event offline with a fixed seed: the same picture for the same settings.</summary>
        public static PreviewRender Render(KlangEventSO asset, IReadOnlyDictionary<string, float> values, float maxSeconds = 1f) => new PreviewRender(engine =>
        {
            engine.Register(asset);
            foreach (KeyValuePair<string, float> v in values) engine.SetGlobalRtpc(KlangRtpcId.From(v.Key), v.Value);
            engine.Play(new KlangPlayRequest(asset.Id).WithSeed(1).With(KlangPlayFlags.IgnoreCooldown));
        }, maxSeconds);
    }
}
