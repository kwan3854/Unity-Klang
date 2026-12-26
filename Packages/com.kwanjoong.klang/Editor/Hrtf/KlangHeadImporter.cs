#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using Klang.Native;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;

namespace Klang.Editor.Hrtf
{
    /// <summary>Imports tables that <c>klang-bake hrtf</c> wrote, one or more after each other.</summary>
    [ScriptedImporter(1, "klhr")]
    public sealed class KlangHeadImporter : ScriptedImporter
    {
        public override void OnImportAsset(AssetImportContext ctx) => KlangHeadAsset.Add(ctx, File.ReadAllBytes(FileUtil.GetPhysicalPath(ctx.assetPath)));
    }

    internal static class KlangHeadAsset
    {
        internal static void Add(AssetImportContext ctx, byte[] tables)
        {
            if (Read(tables).Count == 0)
            {
                ctx.LogImportError(Path.GetFileName(ctx.assetPath) + " is damaged or not a head of Klang.");
                return;
            }

            var asset = new TextAsset(new ReadOnlySpan<byte>(tables)) { name = Path.GetFileNameWithoutExtension(ctx.assetPath) };
            ctx.AddObjectToAsset("head", asset);
            ctx.SetMainObject(asset);
        }

        /// <summary>All tables of an asset, or none if anything about it is wrong.</summary>
        internal static List<NativeHrtfTableDesc> Read(ReadOnlySpan<byte> tables)
        {
            var found = new List<NativeHrtfTableDesc>();
            for (int at = 0; at < tables.Length;)
            {
                if (!KlangHeadFile.Read(tables, ref at, out KlangHeadTable table))
                {
                    found.Clear();
                    break;
                }

                found.Add(table.Desc);
            }

            return found;
        }
    }
}
