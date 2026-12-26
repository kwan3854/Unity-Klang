#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>The bank and the shared assets that an event belongs to.</summary>
    internal static class StudioBank
    {
        /// <summary>The bank that has the event: the one of the settings first. Null when no bank has it.</summary>
        public static KlangBankSO? Of(KlangEventSO asset)
        {
            KlangSettings? settings = KlangSettings.Load();
            if (settings != null && settings.bank != null && settings.bank.events.Contains(asset)) return settings.bank;
            foreach (KlangBankSO bank in StudioAssets.FindAll<KlangBankSO>()) if (bank.events.Contains(asset)) return bank;
            return null;
        }

        /// <summary>The parameter definitions of the game: those of the bank, or else the first ones in the project.</summary>
        public static KlangParametersSO? Parameters()
        {
            KlangSettings? settings = KlangSettings.Load();
            if (settings != null && settings.bank != null && settings.bank.parameters != null) return settings.bank.parameters;
            List<KlangParametersSO> all = StudioAssets.FindAll<KlangParametersSO>();
            return all.Count > 0 ? all[0] : null;
        }
    }

    /// <summary>When an event does not start, and who has to go when there are too many.</summary>
    internal sealed class LimitsPanel : VisualElement
    {
        public LimitsPanel(KlangEventSO asset, SerializedObject serialized, KlangMixerSO? mixer, Action edited)
        {
            name = "limits";
            Add(Ui.Panel("Limits", out VisualElement body).Class("klang-plain"));
            foreach ((string field, string label) in new[] { ("cooldownSeconds", "Cooldown, s"), ("maxInstances", "At most"), ("limitPerEmitter", "Per emitter"), ("steal", "When full"), ("priority", "Priority"), ("virtualize", "Virtualize") })
                body.Add(StudioAssets.Field(serialized, field, label));

            var groups = new List<int> { 0 };
            if (mixer != null) foreach (KlangMixerSO.PolyphonyGroup group in mixer.polyphonyGroups) if (group != null && !groups.Contains(group.id)) groups.Add(group.id);
            if (!groups.Contains(asset.polyphonyGroup)) groups.Add(asset.polyphonyGroup);
            string Name(int id)
            {
                if (id == 0) return "None";
                KlangMixerSO.PolyphonyGroup? group = mixer != null ? mixer.polyphonyGroups.Find(g => g != null && g.id == id) : null;
                return group == null ? id + " (not in the open mixer)" : group.name + ", at most " + group.maxInstances;
            }

            var shared = new PopupField<int>("Group", groups, asset.polyphonyGroup, Name, Name) { name = "group", tooltip = "A limit shared with other events. Groups are made in the Mixer tab" };
            shared.RegisterValueChangedCallback(e => StudioAssets.Set(asset, "polyphonyGroup", e.newValue));
            body.Add(shared);

            Bar("Quietest", "audibilityCullDb", asset.audibilityCullDb, -144f, 0f, -144f, static v => v <= -143.5f ? "any" : v.ToString("0", CultureInfo.InvariantCulture) + " dB", "A one-shot that would arrive below this level does not start at all");
            Bar("Farthest", "maxDistance", asset.maxDistance, 0f, 200f, 0f, static v => v <= 0f ? "any" : v.ToString("0", CultureInfo.InvariantCulture) + " m", "A one-shot from further away does not start at all").TypedMax = 100000f;
            bool isHdr = mixer != null && mixer.hdr.Enabled;
            Bar("HDR level", "hdrLevelDb", asset.hdrLevelDb, -40f, 60f, 0f, static v => v.ToString("+0;-0;0", CultureInfo.InvariantCulture) + " dB", "How loud it is in the world, beyond what speakers can play. An explosion is about +24", 0f);
            if (!isHdr) body.Add(Ui.Text(mixer == null ? "The HDR level needs a mixer with HDR loudness." : "HDR loudness is off in the open mixer, so the HDR level does nothing yet.", "klang-caption", "klang-wrap"));

            ValueBar Bar(string label, string field, float value, float min, float max, float neutral, Func<float, string> format, string tip, float? origin = null)
            {
                var bar = new ValueBar(label, min, max, neutral, format, origin) { name = field, tooltip = tip };
                bar.SetWithoutNotify(value);
                bar.Changed += v => { StudioAssets.Set(asset, field, v); edited(); };
                body.Add(bar);
                return bar;
            }
        }
    }

    /// <summary>How a build stores the clip of a layer. The rule is in the bank, because the clip may be used by several events.</summary>
    internal sealed class StoragePanel : VisualElement
    {
        private readonly VisualElement _body;
        private readonly KlangEventSO _event;
        private readonly AudioClip _clip;

        public StoragePanel(KlangEventSO asset, AudioClip clip)
        {
            _event = asset;
            _clip = clip;
            name = "storage";
            Add(Ui.Panel("Storage in a build", out _body));
            Rebuild();
        }

        private void Rebuild()
        {
            _body.Clear();
            KlangBankSO? bank = StudioBank.Of(_event);
            KlangMediaRule? rule = bank != null ? bank.media.Find(r => r != null && r.clip == _clip) : null;
            KlangClipStorage chosen = rule?.storage ?? KlangClipStorage.Auto, used = chosen == KlangClipStorage.Auto ? Automatic(_clip.length) : chosen;
            int kilobits = rule?.kilobitsPerSecond ?? 128;
            var storage = new PopupField<KlangClipStorage>(new List<KlangClipStorage> { KlangClipStorage.Auto, KlangClipStorage.PcmInRam, KlangClipStorage.AdpcmInRam, KlangClipStorage.VorbisStream, KlangClipStorage.OpusStream }, chosen, Title, Title) { name = "clip-storage", tooltip = "For '" + _clip.name + "' in every event of the bank" };
            storage.SetEnabled(bank != null);
            storage.RegisterValueChangedCallback(e => { Set(bank!, _clip, e.newValue, kilobits); Rebuild(); });
            _body.Add(storage);
            bool isStream = used == KlangClipStorage.VorbisStream || used == KlangClipStorage.OpusStream;
            if (isStream && rule != null && chosen != KlangClipStorage.Auto)
            {
                var rate = new ValueBar("Bit rate", 32f, 320f, 128f, static v => Mathf.RoundToInt(v) + " kbit/s") { name = "clip-kilobits" };
                rate.SetWithoutNotify(kilobits);
                rate.Changed += v => { int index = bank!.media.IndexOf(rule); if (index >= 0) StudioAssets.Set(bank, "media.Array.data[" + index + "].kilobitsPerSecond", Mathf.RoundToInt(v)); };
                _body.Add(rate);
            }

            _body.Add(Ui.Text((chosen == KlangClipStorage.Auto ? "Automatic: " + Title(used) + ". " : "") + Cost(used, _clip.length, _clip.channels, _clip.frequency, kilobits), "klang-caption", "klang-wrap"));
            if (bank == null) _body.Add(Ui.Text("No bank has this event yet, so there is nowhere to keep a choice.", "klang-caption", "klang-wrap"));
        }

        /// <summary>Automatic is the absence of a rule, so the bank stays short.</summary>
        public static void Set(KlangBankSO bank, AudioClip clip, KlangClipStorage storage, int kilobits) => EventGraph.Edit(bank, "Clip Storage", () =>
        {
            int index = bank.media.FindIndex(r => r != null && r.clip == clip);
            if (storage == KlangClipStorage.Auto) { if (index >= 0) bank.media.RemoveAt(index); return; }
            if (index < 0) { bank.media.Add(new KlangMediaRule { clip = clip }); index = bank.media.Count - 1; }
            bank.media[index].storage = storage;
            bank.media[index].kilobitsPerSecond = kilobits;
        });

        /// <summary>SPEC_04, 4.1. The baker may still keep a clip as PCM when ADPCM would be too noisy.</summary>
        public static KlangClipStorage Automatic(float seconds) => seconds <= 0.5f ? KlangClipStorage.PcmInRam : seconds <= 10f ? KlangClipStorage.AdpcmInRam : KlangClipStorage.VorbisStream;

        private static string Title(KlangClipStorage storage) => storage switch
        {
            KlangClipStorage.PcmInRam => "PCM in memory", KlangClipStorage.AdpcmInRam => "ADPCM in memory", KlangClipStorage.VorbisStream => "Vorbis, streamed", KlangClipStorage.OpusStream => "Opus, streamed", _ => "Automatic",
        };

        public static string Cost(KlangClipStorage storage, float seconds, int channels, int rate, int kilobits)
        {
            double frames = (double)seconds * rate;
            switch (storage)
            {
                case KlangClipStorage.PcmInRam: return "About " + Units.Bytes((long)(frames * channels * 2.0)) + " in memory.";
                case KlangClipStorage.AdpcmInRam: return "About " + Units.Bytes((long)(Math.Ceiling(frames / 505.0) * 256.0 * channels)) + " in memory, a quarter of PCM.";
                default: return "About " + Units.Bytes((long)(seconds * kilobits * 125.0)) + " on disk, and 0.4 MB in memory while it plays.";
            }
        }
    }

    /// <summary>Range, default and speed of the game parameters this event listens to. They are shared by the whole game.</summary>
    internal sealed class DefinitionsPanel : VisualElement
    {
        private readonly VisualElement _body;
        private readonly KlangEventSO _event;
        private readonly Action _edited;

        public DefinitionsPanel(KlangEventSO asset, Action edited)
        {
            _event = asset;
            _edited = edited;
            name = "definitions";
            Add(Ui.Panel("Game parameters", out _body));
            Rebuild();
        }

        private void Rebuild()
        {
            _body.Clear();
            KlangParametersSO? shared = StudioBank.Parameters();
            HashSet<string> used = EventGraph.UsedParameters(_event);
            if (used.Count == 0) { _body.Add(Ui.Text("This event listens to no parameter.", "klang-dim", "klang-wrap")); return; }
            var names = new List<string>(used);
            names.Sort(StringComparer.Ordinal);
            foreach (string item in names)
            {
                string parameter = item;
                int index = shared != null ? shared.parameters.FindIndex(d => d != null && d.name == parameter) : -1;
                if (index < 0)
                {
                    _body.Add(Ui.Row(Ui.Text(parameter, "klang-ellipsis"), Ui.Spacer(), new StudioButton(Icon.Plus, "Define", "Give it a range, a default and a speed", () => { Define(parameter); Rebuild(); }, "klang-button--quiet") { name = "define-" + parameter }));
                    continue;
                }

                KlangParameterDef d = shared!.parameters[index];
                string path = "parameters.Array.data[" + index + "].";
                var each = new Toggle("Each sound has its own value") { value = d.perInstance };
                each.RegisterValueChangedCallback(e => StudioAssets.Set(shared, path + "perInstance", e.newValue));
                _body.Add(new VisualElement { name = "definition" }.Class("klang-snapshot").With(
                    Ui.Row(Ui.Text(parameter, "klang-panel__title"), Ui.Spacer(), new StudioButton(Icon.Remove, "", "Forget this definition. The event keeps its curves", () => { EventGraph.Edit(shared, "Remove Parameter", () => shared.parameters.RemoveAt(index)); _edited(); Rebuild(); }, "klang-button--quiet").Class("klang-button--small")),
                    Ui.Row(Field("Min", "min", d.min), Field("Max", "max", d.max), Field("Default", "defaultValue", d.defaultValue)),
                    Ui.Row(Field("Up /s", "seekUpPerSecond", d.seekUpPerSecond), Field("Down /s", "seekDownPerSecond", d.seekDownPerSecond)), Ui.Text("A speed of 0 jumps.", "klang-caption"), each));

                VisualElement Field(string label, string field, float value)
                {
                    var number = new FloatField { value = value, isDelayed = true, name = "definition-" + field };
                    number.RegisterValueChangedCallback(e => { StudioAssets.Set(shared, path + field, e.newValue); _edited(); });
                    return Ui.Column(Ui.Text(label, "klang-caption"), number).Class("klang-grow");
                }
            }

            KlangSettings? settings = KlangSettings.Load();
            if (shared != null && settings != null && settings.bank != null && settings.bank.parameters == null)
                _body.Add(Ui.Row(Ui.Text("The bank does not use '" + shared.name + "' yet.", "klang-caption", "klang-wrap", "klang-grow"), new StudioButton(null, "Use", "Put these definitions into the bank", () => { EventGraph.Edit(settings.bank, "Use Parameters", () => settings.bank.parameters = shared); Rebuild(); }, "klang-button--quiet")));
        }

        /// <summary>Starts from the range that the curves of this event cover.</summary>
        public void Define(string parameter)
        {
            KlangParametersSO shared = StudioBank.Parameters() ?? StudioAssets.Create<KlangParametersSO>("Parameters");
            (float min, float max) = RtpcPanel.RangeOf(_event, parameter);
            EventGraph.Edit(shared, "Define Parameter", () => shared.parameters.Add(new KlangParameterDef { name = parameter, min = min, max = max, defaultValue = min }));
            _edited();
        }
    }
}
