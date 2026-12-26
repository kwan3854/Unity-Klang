#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine.Serialization;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Unity saves event nodes and effects under random ids. That would make every import a new file, so an import keeps the id
    /// that a node had before, and gives new nodes an id that follows from the content: the same JSON always gives the same file.
    /// </summary>
    internal static class KlangReferenceIds
    {
        /// <summary>Call it before Unity serializes <paramref name="asset"/> for the first time; an id cannot be changed later.</summary>
        internal static void Assign(KlangAssetSO asset, KlangAssetSO? previous)
        {
            var before = new Dictionary<long, object>();
            if (previous != null) foreach ((long slot, object item) in Slots(previous)) before[slot] = item;

            var taken = new HashSet<long>();
            var fresh = new List<(long Slot, object Item)>();
            foreach ((long slot, object item) in Slots(asset))
            {
                if (ManagedReferenceUtility.GetManagedReferenceIdForObject(asset, item) >= 0) continue;
                long id = -1;
                if (before.TryGetValue(slot, out object? old) && old.GetType() == item.GetType()) id = ManagedReferenceUtility.GetManagedReferenceIdForObject(previous, old);
                if (id >= 0 && taken.Add(id)) ManagedReferenceUtility.SetManagedReferenceIdForObject(asset, item, id);
                else fresh.Add((slot, item));
            }

            foreach ((long slot, object item) in fresh)
            {
                long id = slot;
                while (!taken.Add(id)) id += 1L << 32;
                ManagedReferenceUtility.SetManagedReferenceIdForObject(asset, item, id);
            }
        }

        /// <summary>Every polymorphic object with a number that says where it belongs: the node id, or bus and rack slot.</summary>
        private static IEnumerable<(long, object)> Slots(KlangAssetSO asset)
        {
            if (asset is KlangEventSO graph)
            {
                foreach (KlangNode? node in graph.nodes) if (node != null) yield return (Math.Max(node.id, 1), node);
            }
            else if (asset is KlangMixerSO mixer)
            {
                foreach (KlangMixerSO.Bus? bus in mixer.buses)
                {
                    if (bus == null) continue;
                    for (int i = 0; i < bus.rack.Count; i++) if (bus.rack[i] != null) yield return (((long)bus.id + 1) * 100 + i, bus.rack[i]);
                }
            }
        }
    }
}
