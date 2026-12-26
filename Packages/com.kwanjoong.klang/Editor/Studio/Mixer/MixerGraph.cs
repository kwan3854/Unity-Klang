#nullable enable
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>The bus tree: lookups, the solo rule, and the shared dB scale of faders and meters.</summary>
    internal static class MixerGraph
    {
        public static KlangMixerSO.Bus? Find(KlangMixerSO? mixer, KlangBusKind id)
        {
            if (mixer != null) foreach (KlangMixerSO.Bus bus in mixer.buses) if (bus.id == id) return bus;
            return null;
        }

        /// <summary>The buses of the asset, or the eight built-in ones without an asset.</summary>
        public static List<KlangBusKind> BusIds(KlangMixerSO? mixer)
        {
            var ids = new List<KlangBusKind>();
            if (mixer != null) foreach (KlangMixerSO.Bus bus in mixer.buses) if (!ids.Contains(bus.id)) ids.Add(bus.id);
            if (ids.Count == 0) for (int i = 0; i < (int)KlangBusKind.FirstCustom; i++) ids.Add((KlangBusKind)i);
            return ids;
        }

        private static KlangBusKind ParentOf(KlangMixerSO? mixer, KlangBusKind id)
            => Find(mixer, id) is { } bus && bus.parent != id ? bus.parent : KlangBusKind.Master;

        private static bool IsBelow(KlangMixerSO? mixer, KlangBusKind id, KlangBusKind ancestor)
        {
            for (int guard = 0; guard < 32 && id != KlangBusKind.Master; guard++)
            {
                id = ParentOf(mixer, id);
                if (id == ancestor) return true;
            }
            return false;
        }

        /// <summary>
        /// Solo keeps a bus, everything that feeds it and everything it runs through. The two send returns are solo-safe,
        /// so a soloed bus keeps its room.
        /// </summary>
        public static bool IsAudible(KlangMixerSO? mixer, KlangBusKind id, ICollection<KlangBusKind> muted, ICollection<KlangBusKind> soloed)
        {
            if (muted.Contains(id)) return false;
            if (soloed.Count == 0 || soloed.Contains(id) || id == KlangBusKind.Master || id == KlangBusKind.ReverbSend || id == KlangBusKind.DelaySend) return true;
            foreach (KlangBusKind solo in soloed) if (IsBelow(mixer, id, solo) || IsBelow(mixer, solo, id)) return true;
            return false;
        }

        public static string DisplayName(KlangMixerSO.Bus bus) => string.IsNullOrEmpty(bus.name) ? DisplayName(bus.id) : bus.name;
        public static string DisplayName(KlangBusKind id) => id switch
        {
            KlangBusKind.Sfx => "SFX", KlangBusKind.ReverbSend => "Reverb", KlangBusKind.DelaySend => "Delay",
            _ => id < KlangBusKind.FirstCustom ? id.ToString() : "Bus " + (int)id,
        };

        /// <summary>Fills an empty mixer with the eight built-in buses, a reverb on its send and a Voice over Music duck.</summary>
        public static void AddDefaultBuses(KlangMixerSO mixer)
        {
            Undo.RegisterCompleteObjectUndo(mixer, "Add Default Buses");
            for (int i = 0; i < (int)KlangBusKind.FirstCustom; i++)
            {
                var id = (KlangBusKind)i;
                if (Find(mixer, id) != null) continue;
                var bus = new KlangMixerSO.Bus { id = id, name = DisplayName(id), parent = KlangBusKind.Master };
                if (id == KlangBusKind.ReverbSend) bus.rack.Add(new KlangReverbDsp { wetDb = -6f });
                if (id == KlangBusKind.DelaySend) bus.rack.Add(new KlangDelayDsp());
                mixer.buses.Add(bus);
            }
            if (mixer.ducking.Count == 0) mixer.ducking.Add(new KlangMixerSO.DuckRule());
            EditorUtility.SetDirty(mixer);
        }

        // dB, height. Close to a console fader: most of the travel sits between -24 and +12 dB.
        private static readonly (float Db, float Y)[] Scale = { (-80f, 0f), (-60f, 0.04f), (-40f, 0.16f), (-24f, 0.36f), (-18f, 0.46f), (-12f, 0.57f), (-6f, 0.69f), (0f, 0.82f), (12f, 1f) };
        public static readonly float[] Ticks = { 12f, 6f, 0f, -6f, -12f, -18f, -24f, -40f, -60f };

        public static float ToHeight(float db)
        {
            if (!(db > Scale[0].Db)) return 0f;
            for (int i = 1; i < Scale.Length; i++)
                if (db <= Scale[i].Db) return Mathf.Lerp(Scale[i - 1].Y, Scale[i].Y, (db - Scale[i - 1].Db) / (Scale[i].Db - Scale[i - 1].Db));
            return 1f;
        }

        public static float ToDb(float height)
        {
            if (height <= 0f) return -80f;
            for (int i = 1; i < Scale.Length; i++)
                if (height <= Scale[i].Y) return Mathf.Lerp(Scale[i - 1].Db, Scale[i].Db, (height - Scale[i - 1].Y) / (Scale[i].Y - Scale[i - 1].Y));
            return 12f;
        }

        public static string Format(float db) => db <= -79.95f ? "-∞" : db.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture);
    }
}
