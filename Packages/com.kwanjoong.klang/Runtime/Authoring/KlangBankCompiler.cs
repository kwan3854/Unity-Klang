#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Turns a bank and everything it refers to into flat tables. Runs when a bank loads, so it allocates; nothing after it
    /// does. The result depends only on the content: list order in the bank or in the matrix does not change one byte.
    /// </summary>
    public static class KlangBankCompiler
    {
        /// <summary>
        /// Never throws. An asset with a structural error is left out and named in <paramref name="report"/>, so one broken
        /// event cannot silence a game. The baker is stricter: it refuses any error.
        /// </summary>
        public static KlangResult<KlangCompiledBank> Compile(KlangBankSO? bank, KlangReport? report = null)
        {
            if (bank == null) return KlangError.BankNotLoaded;
            report ??= new KlangReport();
            bank.Validate(report);
            return Compile(new Content(bank), report);
        }

        /// <summary>What an engine without a bank plays: every contact of two materials, and the built-in buses.</summary>
        internal static KlangCompiledBank Procedural() => Compile(new Content(null), new KlangReport());

        /// <summary>
        /// One asset as if a bank held nothing else, for live editing. Its table is empty when the asset has a structural
        /// error. The 1,536 contacts are only there for a material matrix.
        /// </summary>
        internal static KlangCompiledBank Compile(KlangAssetSO asset, KlangReport report)
        {
            var content = new Content(null) { SkipMatrix = !(asset is KlangMaterialMatrixSO) };
            switch (asset)
            {
                case KlangEventSO item: content.Events.Add(item); break;
                case KlangMusicTrackSO item: content.Music.Add(item); break;
                case KlangSnapshotSO item: content.Snapshots.Add(item); break;
                case KlangMaterialMatrixSO item: content.Materials = item; break;
                case KlangMixerSO item: content.Mixer = item; break;
                case KlangModulatorSO item: content.Modulators.Add(item); break;
                case KlangParametersSO item: content.Parameters = item; break;
            }

            return Compile(content, report);
        }

        private sealed class Content
        {
            internal readonly KlangId Id;
            internal KlangMixerSO? Mixer;
            internal KlangMaterialMatrixSO? Materials;
            internal readonly List<KlangEventSO> Events;
            internal readonly List<KlangMusicTrackSO> Music;
            internal readonly List<KlangSnapshotSO> Snapshots;
            internal readonly List<KlangAcousticMaterialSO> Surfaces;
            /// <summary>On top of those that the events use.</summary>
            internal readonly List<KlangModulatorSO> Modulators = new List<KlangModulatorSO>();
            internal KlangParametersSO? Parameters;
            internal bool SkipMatrix;

            internal Content(KlangBankSO? bank)
            {
                Events = bank != null ? bank.events : new List<KlangEventSO>();
                Music = bank != null ? bank.music : new List<KlangMusicTrackSO>();
                Snapshots = bank != null ? bank.snapshots : new List<KlangSnapshotSO>();
                Surfaces = bank != null ? bank.acousticMaterials : new List<KlangAcousticMaterialSO>();
                if (bank == null) return;
                Id = bank.Id;
                Mixer = bank.mixer;
                Materials = bank.materials;
                Parameters = bank.parameters;
            }
        }

        private static KlangCompiledBank Compile(Content content, KlangReport report)
        {
            var tables = new KlangTableBuilder();
            var result = new KlangCompiledBank();
            KlangMaterialMatrixSO? materials = Usable(content.Materials, report) ? content.Materials : null;
            KlangMixerSO? mixer = Usable(content.Mixer, report) ? content.Mixer : null;

            result._info[0] = Info(content.Id, materials);

            List<KlangEventSO> events = Pick(content.Events, report);
            Dictionary<KlangAttenuationSO, int> attenuations = Attenuations(events, result, tables, report);
            Dictionary<KlangModulatorSO, int> modulators = Modulators(events, content.Modulators, result, report);
            new KlangEventFlattener(tables, attenuations, modulators).Compile(events, result);
            if (Usable(content.Parameters, report)) result._parameters = content.Parameters!.Compile();
            if (!content.SkipMatrix) result._matrix = KlangMatrixTable.Compile(materials, tables);
            KlangMixerCompiler.Compile(mixer, result);
            KlangMixerCompiler.Compile(Pick(content.Snapshots, report), result);
            var ints = new List<int>();
            KlangMusicCompiler.Compile(Pick(content.Music, report), result, tables, ints);
            Surfaces(Pick(content.Surfaces, report), result);

            result._links = tables.Links.ToArray();
            result._ints = ints.ToArray();
            result._values = tables.Values.ToArray();
            result._ids = tables.Ids.ToArray();
            result._modes = tables.Modes.ToArray();
            result._curvePoints = tables.CurvePoints.ToArray();
            result._rolloffPoints = tables.RolloffPoints.ToArray();
            result._clips = tables.Clips.ToArray();
            return result.Seal();
        }

        /// <summary>
        /// The clips of a bank in the order of their rows, without compiling it: what a baked file needs to play. It must walk
        /// the assets exactly like <see cref="Compile"/>; a test compares the two.
        /// </summary>
        public static AudioClip?[] CollectClips(KlangBankSO bank)
        {
            var tables = new KlangTableBuilder();
            foreach (KlangEventSO asset in Distinct(bank.events))
            {
                KlangNode? root = asset.FindNode(asset.rootId);
                if (root != null) KlangEventFlattener.CollectClips(asset, root, tables, new HashSet<int>());
            }

            if (bank.materials != null)
            {
                var cells = new List<KlangMaterialMatrixSO.Cell>(bank.materials.cells);
                KlangAssetSO.Sort(cells, static (a, b) => KlangMatrixTable.Index(a.striker, a.target, a.modifier) - KlangMatrixTable.Index(b.striker, b.target, b.modifier));
                foreach (KlangMaterialMatrixSO.Cell cell in cells) { tables.AddClips(cell.transients); tables.AddClips(cell.tails); tables.AddClips(cell.surface); }
            }

            foreach (KlangMusicTrackSO asset in Distinct(bank.music))
            {
                foreach (KlangMusicTrackSO.Segment segment in asset.segments) foreach (AudioClip? clip in segment.clips) tables.AddClip(clip);
                foreach (KlangMusicTrackSO.Stinger stinger in asset.stingers) tables.AddClip(stinger.clip);
            }

            return tables.Clips.ToArray();
        }

        private static bool Usable(KlangAssetSO? asset, KlangReport report)
        {
            if (asset == null) return false;
            int before = report.BlockingCount;
            asset.Validate(report);
            return report.BlockingCount == before;
        }

        /// <summary>Every asset once, sorted by id. Of two assets with one id the first by key wins.</summary>
        private static List<T> Distinct<T>(List<T> source) where T : KlangAssetSO
        {
            var sorted = new List<T>(source);
            sorted.RemoveAll(static asset => asset == null);
            sorted.Sort(static (a, b) => a.Id.Value == b.Id.Value ? KlangAssetSO.ByKey(a, b) : a.Id.Value.CompareTo(b.Id.Value));
            for (int i = sorted.Count - 1; i > 0; i--) if (sorted[i].Id == sorted[i - 1].Id) sorted.RemoveAt(i);
            return sorted;
        }

        private static List<T> Pick<T>(List<T> source, KlangReport report) where T : KlangAssetSO
        {
            List<T> picked = Distinct(source);
            picked.RemoveAll(asset => !Usable(asset, report));
            return picked;
        }

        private static Dictionary<KlangAttenuationSO, int> Attenuations(List<KlangEventSO> events, KlangCompiledBank result, KlangTableBuilder tables, KlangReport report)
        {
            var sources = new List<KlangAttenuationSO>();
            foreach (KlangEventSO asset in events)
                if (asset.attenuation != null && !sources.Contains(asset.attenuation)) sources.Add(asset.attenuation);

            var rows = new Dictionary<KlangAttenuationSO, int>();
            var compiled = new List<KlangCompiledAttenuation>();
            foreach (KlangAttenuationSO asset in Pick(sources, report))
            {
                rows.Add(asset, compiled.Count);
                compiled.Add(asset.Compile(tables));
            }

            result._attenuations = compiled.ToArray();
            return rows;
        }

        private static Dictionary<KlangModulatorSO, int> Modulators(List<KlangEventSO> events, List<KlangModulatorSO> more, KlangCompiledBank result, KlangReport report)
        {
            var sources = new List<KlangModulatorSO>(more);
            foreach (KlangEventSO asset in events)
                foreach (KlangModulatorRoute route in asset.modulators)
                    if (route.modulator != null && !sources.Contains(route.modulator)) sources.Add(route.modulator);

            List<KlangModulatorSO> picked = Pick(sources, report);
            var rows = new Dictionary<KlangModulatorSO, int>();
            result._modulators = new KlangCompiledModulator[picked.Count];
            for (int i = 0; i < picked.Count; i++)
            {
                rows.Add(picked[i], i);
                result._modulators[i] = picked[i].Compile();
            }

            return rows;
        }

        private static KlangBankInfo Info(KlangId id, KlangMaterialMatrixSO? materials)
        {
            var info = new KlangBankInfo { Id = id, FoleyBus = (int)KlangBusKind.Foley, FoleyMaxInstances = 16, FoleySteal = (int)KlangEventSO.Steal.Oldest, FoleyCullDb = -144f };
            if (materials == null) return info;
            info.FoleyBus = (int)materials.bus;
            info.FoleyMaxInstances = Mathf.Clamp(materials.maxInstances, 1, 64);
            info.FoleySteal = (int)materials.steal;
            info.FoleyCooldownSeconds = materials.cooldownSeconds;
            info.FoleyCullDb = materials.audibilityCullDb;
            info.FoleyMaxDistance = materials.maxDistance;
            info.FoleyHdrLevelDb = materials.hdrLevelDb;
            return info;
        }

        private static void Surfaces(List<KlangAcousticMaterialSO> assets, KlangCompiledBank result)
        {
            result._surfaces = new KlangCompiledSurface[assets.Count];
            for (int i = 0; i < assets.Count; i++)
            {
                KlangAcousticMaterialSO asset = assets[i];
                result._surfaces[i] = new KlangCompiledSurface
                {
                    Id = asset.Id, Material = asset.material, Modifier = asset.modifier, LayerMask = asset.layers.value, Acoustics = asset.Acoustics,
                };
            }
        }
    }
}
