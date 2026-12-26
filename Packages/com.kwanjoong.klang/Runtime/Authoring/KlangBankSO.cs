#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// A text list of what loads together. It holds references only: the native data is baked into Library/ and into the
    /// player build, never into the repository.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Bank", fileName = "KlangBank")]
    public sealed class KlangBankSO : KlangAssetSO
    {
        public KlangMixerSO? mixer;
        public KlangMaterialMatrixSO? materials;
        public List<KlangEventSO> events = new List<KlangEventSO>();
        public List<KlangMusicTrackSO> music = new List<KlangMusicTrackSO>();
        public List<KlangSnapshotSO> snapshots = new List<KlangSnapshotSO>();
        public List<KlangAcousticMaterialSO> acousticMaterials = new List<KlangAcousticMaterialSO>();
        [Tooltip("Storage of single clips in a build. Every other clip follows the automatic choice")] public List<KlangMediaRule> media = new List<KlangMediaRule>();
        [Tooltip("Ranges, defaults and speeds of the game parameters")] public KlangParametersSO? parameters;

        /// <summary>Every asset the bank needs, once each, attenuations and modulators of its events included. Empty slots are skipped.</summary>
        public void CollectAssets(List<KlangAssetSO> into)
        {
            var seen = new HashSet<KlangAssetSO>();
            Add(mixer);
            Add(materials);
            foreach (KlangEventSO item in events)
            {
                Add(item);
                if (item == null) continue;
                Add(item.attenuation);
                foreach (KlangModulatorRoute? route in item.modulators) if (route != null) Add(route.modulator);
            }

            foreach (KlangMusicTrackSO item in music) Add(item);
            foreach (KlangSnapshotSO item in snapshots) Add(item);
            foreach (KlangAcousticMaterialSO item in acousticMaterials) Add(item);
            Add(parameters);

            void Add(KlangAssetSO? asset)
            {
                if (asset != null && seen.Add(asset)) into.Add(asset);
            }
        }

        public override bool Canonicalize()
        {
            bool changed = base.Canonicalize();
            changed |= Sort(events, ByKey);
            changed |= Sort(music, ByKey);
            changed |= Sort(snapshots, ByKey);
            return Sort(acousticMaterials, ByKey) || changed;
        }

        protected override void CollectIssues(KlangReport report)
        {
            List(events, "events", int.MaxValue, report);
            List(music, "music", 64, report);
            List(snapshots, "snapshots", 64, report);
            List(acousticMaterials, "acousticMaterials", int.MaxValue, report);

            var assets = new List<KlangAssetSO>();
            CollectAssets(assets);
            var byId = new Dictionary<KlangId, KlangAssetSO>();
            int curves = 0;
            foreach (KlangAssetSO asset in assets)
            {
                if (asset is KlangAttenuationSO { model: KlangAttenuationSO.Model.Curve }) curves++;
                if (!asset.Id.IsValid) continue;
                if (!byId.TryGetValue(asset.Id, out KlangAssetSO? other)) { byId.Add(asset.Id, asset); continue; }
                bool same = asset.Key == other.Key;
                report.Error(same ? KlangIssueCode.DuplicateKey : KlangIssueCode.HashCollision, "",
                    same ? "'" + other.name + "' and '" + asset.name + "' both have the key '" + asset.Key + "'"
                        : "the keys '" + other.Key + "' and '" + asset.Key + "' have the same id; rename one");
            }

            if (curves > KlangAttenuationSO.MaxCurves)
                report.Error(KlangIssueCode.CapacityExceeded, "events", curves + " attenuations use a custom curve; one engine holds " + KlangAttenuationSO.MaxCurves);
            KlangModulationRules.Bank(this, assets, report);
            Surfaces(report);
        }

        private static void List<T>(List<T> list, string field, int limit, KlangReport report) where T : KlangAssetSO
        {
            var seen = new HashSet<T>();
            for (int i = 0; i < list.Count; i++)
            {
                if (list[i] == null) report.Error(KlangIssueCode.MissingReference, field + "[" + i + "]", "the reference is missing");
                else if (!seen.Add(list[i])) report.Warn(KlangIssueCode.DuplicateEntry, field + "[" + i + "]", "'" + list[i].Key + "' is listed twice");
            }

            if (seen.Count > limit) report.Error(KlangIssueCode.CapacityExceeded, field, seen.Count + " entries; one engine holds " + limit);
        }

        /// <summary>A collider resolves to one material, so a physics material or a layer may have only one owner.</summary>
        private void Surfaces(KlangReport report)
        {
            var owners = new Dictionary<PhysicsMaterial, KlangAcousticMaterialSO>();
            var layers = new KlangAcousticMaterialSO?[32];
            foreach (KlangAcousticMaterialSO asset in acousticMaterials)
            {
                if (asset == null) continue;
                foreach (PhysicsMaterial physics in asset.physicsMaterials)
                {
                    if (physics == null) continue;
                    if (!owners.TryGetValue(physics, out KlangAcousticMaterialSO? owner)) owners.Add(physics, asset);
                    else if (owner != asset) report.Error(KlangIssueCode.DuplicateEntry, "acousticMaterials", "'" + owner.Key + "' and '" + asset.Key + "' both claim the physics material '" + physics.name + "'");
                }

                for (int layer = 0; layer < 32; layer++)
                {
                    if ((asset.layers.value & (1 << layer)) == 0) continue;
                    KlangAcousticMaterialSO? owner = layers[layer];
                    if (owner == null) layers[layer] = asset;
                    else if (owner != asset) report.Error(KlangIssueCode.DuplicateEntry, "acousticMaterials", "'" + owner.Key + "' and '" + asset.Key + "' both claim layer " + layer);
                }
            }
        }
    }
}
