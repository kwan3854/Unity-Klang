#nullable enable
using System.Collections.Generic;
using UnityEngine;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;

namespace Klang.Authoring
{
    /// <summary>The five slapstick contacts of SPEC_02.</summary>
    public enum KlangHeroPair : byte
    {
        /// <summary>WoodHard x ClaySkinSlap: a mallet on a bald head slaps.</summary>
        MalletOnHead = 0,
        /// <summary>WoodHard x EnamelPot: the same mallet clangs on a pot.</summary>
        MalletOnPot = 1,
        /// <summary>WoodHard x PlasticHard: a hollow knock on a hard hat.</summary>
        MalletOnHardHat = 2,
        /// <summary>WoodHard x ThinTin: a bright rattle on a colander.</summary>
        MalletOnColander = 3,
        /// <summary>Rubber x ClaySkinSlap: a plunger pops off a head.</summary>
        PlungerOnHead = 4,
    }

    /// <summary>
    /// Builds ready-made assets in memory; the Editor or a game decides where they live. The numbers are art-directed starting
    /// points to tune by ear, not measurements.
    /// </summary>
    public static class KlangAssetFactory
    {
        public const int HeroPairs = 5;

        public static T Create<T>(string key) where T : KlangAssetSO
        {
            var asset = ScriptableObject.CreateInstance<T>();
            asset.SetKey(key);
            int slash = asset.Key.LastIndexOf('/');
            asset.name = asset.Key.Substring(slash + 1);
            return asset;
        }

        /// <summary>One of the 16 materials with its SPEC_02 values filled in, ready to be overridden.</summary>
        public static KlangAcousticMaterialSO AcousticMaterial(KlangMaterialKind kind, string folder = "Acoustics")
        {
            kind = KlangMaterialPresets.Known(kind);
            var asset = Create<KlangAcousticMaterialSO>(folder + "/" + kind);
            KlangSurfaceAcoustics preset = KlangMaterialPresets.Get(kind).Acoustics;
            asset.material = kind;
            asset.modifier = KlangMaterialPresets.DefaultModifier(kind);
            asset.absorption1k = preset.Absorption1k;
            asset.absorption4k = preset.Absorption4k;
            asset.transmissionLoss1k = preset.TransmissionLossDb1k;
            asset.transmissionLoss4k = preset.TransmissionLossDb4k;
            asset.scattering = preset.Scattering;
            return asset;
        }

        /// <summary>A matrix with the five hero contacts authored. All other pairs use the procedural defaults.</summary>
        public static KlangMaterialMatrixSO MaterialMatrix(string key = "Materials/Default")
        {
            var asset = Create<KlangMaterialMatrixSO>(key);
            for (int i = 0; i < HeroPairs; i++) asset.cells.Add(HeroCell((KlangHeroPair)i));
            asset.Canonicalize();
            return asset;
        }

        /// <summary>The tuned Dry cell of a hero contact, without samples: add transients to it when you have recordings.</summary>
        public static KlangMaterialMatrixSO.Cell HeroCell(KlangHeroPair pair)
        {
            // Size divides the mode frequencies and damping divides the ring time (SPEC_02).
            switch (pair)
            {
                case KlangHeroPair.MalletOnHead: return Cell(KlangMaterialKind.WoodHard, KlangMaterialKind.ClaySkinSlap, 3f, 0f, size: 1f, damping: 1.2f, brightness: 1.35f);
                case KlangHeroPair.MalletOnPot: return Cell(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, -2f, 2f, size: 1f, damping: 0.9f, brightness: 1.15f);
                case KlangHeroPair.MalletOnHardHat: return Cell(KlangMaterialKind.WoodHard, KlangMaterialKind.PlasticHard, 0f, 2f, size: 1.15f, damping: 1f, brightness: 0.85f);
                case KlangHeroPair.MalletOnColander: return Cell(KlangMaterialKind.WoodHard, KlangMaterialKind.ThinTin, 1f, 1f, size: 0.95f, damping: 0.85f, brightness: 1.4f);
                default:
                    // The air in the rubber cup rings, not the head, so this pair has modes of its own.
                    KlangMaterialMatrixSO.Cell pop = Cell(KlangMaterialKind.Rubber, KlangMaterialKind.ClaySkinSlap, 4f, 3f, size: 1f, damping: 1f, brightness: 1.6f);
                    pop.modes = new List<Mode>
                    {
                        Ring(210f, 1f, 0.085f), Ring(420f, 0.62f, 0.06f), Ring(640f, 0.45f, 0.045f), Ring(930f, 0.3f, 0.034f),
                        Ring(1380f, 0.22f, 0.026f), Ring(2050f, 0.15f, 0.02f), Ring(3100f, 0.09f, 0.015f), Ring(4600f, 0.05f, 0.011f),
                    };
                    return pop;
            }
        }

        /// <summary>The 8 built-in buses, a room-following reverb, a delay, gentle Foley compression, and voice ducking music.</summary>
        public static KlangMixerSO Mixer(string key = "Mixer/Default")
        {
            var asset = Create<KlangMixerSO>(key);
            for (int id = 0; id < (int)KlangBusKind.FirstCustom; id++)
                asset.buses.Add(new KlangMixerSO.Bus { name = ((KlangBusKind)id).ToString(), id = (KlangBusKind)id, parent = KlangBusKind.Master });
            asset.buses[(int)KlangBusKind.Music].gainDb = -6f;
            asset.buses[(int)KlangBusKind.Foley].rack.Add(new KlangCompressorDsp { thresholdDb = -16f, ratio = 2.5f, attackMs = 8f });
            asset.buses[(int)KlangBusKind.ReverbSend].rack.Add(new KlangReverbDsp { wetDb = 0f });
            asset.buses[(int)KlangBusKind.DelaySend].rack.Add(new KlangDelayDsp { wetDb = 0f });
            asset.ducking.Add(new KlangMixerSO.DuckRule());
            return asset;
        }

        /// <summary>A mixer reverb fixed to one of the six rooms, instead of following the scanner.</summary>
        public static KlangReverbDsp RoomReverb(KlangRoomPreset preset) => KlangRoomPresets.Get(preset).ToReverb();

        private static KlangMaterialMatrixSO.Cell Cell(KlangMaterialKind striker, KlangMaterialKind target, float transientDb, float bodyDb, float size, float damping, float brightness)
            => new KlangMaterialMatrixSO.Cell
            {
                striker = striker, target = target, layerGainDb = new Vector3(transientDb, bodyDb, 0f), sizeScale = size, dampingScale = damping, brightness = brightness,
            };

        private static Mode Ring(float hz, float gain, float t60) => new Mode { frequencyHz = hz, relativeGain = gain, t60Seconds = t60 };
    }
}
