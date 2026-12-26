#!/usr/bin/env python3
"""Generate Swiss-editorial Light & Dark SVG charts from docs/benchmarks.json."""
from __future__ import annotations

import html
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DATA = json.loads((ROOT / "docs" / "benchmarks.json").read_text(encoding="utf-8"))
OUT = ROOT / "docs" / "images"

THEMES = {
    "light": {
        "ink": "#18181b",
        "muted": "#52525b",
        "subtle": "#71717a",
        "rule": "#e4e4e7",
        "grid": "#f4f4f5",
        "accent": "#d9381e",
        "bar_base": "#d4d4d8",
        "bar_p50": "#18181b",
        "bar_p99": "#d9381e",
        "box_bg": "#fafafa",
        "box_border": "#e4e4e7",
        "accent_bg": "#fef2f2",
    },
    "dark": {
        "ink": "#f4f4f5",
        "muted": "#a1a1aa",
        "subtle": "#71717a",
        "rule": "#27272a",
        "grid": "#1f1f23",
        "accent": "#ef4423",
        "bar_base": "#3f3f46",
        "bar_p50": "#e4e4e7",
        "bar_p99": "#ef4423",
        "box_bg": "#18181b",
        "box_border": "#27272a",
        "accent_bg": "#271412",
    },
}

FONT_SANS = '"Helvetica Neue", Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Arial, sans-serif'
FONT_MONO = 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace'


def esc(s: object) -> str:
    return html.escape(str(s), quote=True)


def render_gc(t: dict[str, str]) -> str:
    gc = DATA["gc_immunity"]
    max_ms = 120.0
    x0, chart_w = 248.0, 500.0
    scale = chart_w / max_ms
    thresh_x = x0 + gc["threshold_ms"] * scale

    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 318" width="880" height="318" role="img" aria-label="Unity Forced GC Audio Dropout Benchmark">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};font-variant-numeric:tabular-nums;}}</style>',
        f'  <text x="0" y="20" class="s" font-size="14" font-weight="700" fill="{t["ink"]}">Forced Full GC Stress Test — Maximum Audio Callback Gap (Lower is Better)</text>',
        f'  <text x="0" y="38" class="s" font-size="11.5" fill="{t["subtle"]}">Unity {esc(DATA["unity_version"])} · {esc(DATA["hardware"])} · 10 forced GC.Collect() stalls</text>',
        f'  <line x1="0" y1="50" x2="880" y2="50" stroke="{t["rule"]}" stroke-width="1"/>',
    ]

    # Subtle vertical grid ticks
    for ms in (0, 30, 60, 90, 120):
        gx = x0 + ms * scale
        stroke = t["rule"] if ms == 0 else t["grid"]
        lines.append(f'  <line x1="{gx:.1f}" y1="68" x2="{gx:.1f}" y2="256" stroke="{stroke}" stroke-width="1"/>')
        lines.append(f'  <text x="{gx:.1f}" y="274" text-anchor="middle" class="m" font-size="10.5" fill="{t["subtle"]}">{ms} ms</text>')

    # 12 ms threshold rule
    lines.append(f'  <line x1="{thresh_x:.1f}" y1="68" x2="{thresh_x:.1f}" y2="256" stroke="{t["accent"]}" stroke-width="1" stroke-dasharray="3 3" opacity="0.8"/>')
    lines.append(f'  <text x="{thresh_x + 5:.1f}" y="77" class="m" font-size="10" fill="{t["accent"]}">12 ms dropout line</text>')

    y = 94
    for row in gc["rows"]:
        hi = row["highlight"]
        bw = max(6.0, row["gap_ms"] * scale)
        bar_fill = t["accent"] if hi else t["bar_base"]
        lbl_fill = t["ink"] if hi else t["muted"]
        lbl_w = "700" if hi else "500"
        val_fill = t["accent"] if hi else t["muted"]
        val_w = "700" if hi else "500"
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 11}" text-anchor="end" class="s" font-size="12.5" font-weight="{lbl_w}" fill="{lbl_fill}">{esc(row["label"])}</text>')
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 25}" text-anchor="end" class="s" font-size="10.5" fill="{t["subtle"]}">{esc(row["sub"])}</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 2}" width="{bw:.1f}" height="20" rx="2" fill="{bar_fill}"/>')
        tx = x0 + bw + 10
        if hi and tx < thresh_x + 8:
            tx = thresh_x + 8
        lines.append(f'  <text x="{tx:.1f}" y="{y + 16}" class="m" font-size="11.5" font-weight="{val_w}" fill="{val_fill}">{row["gap_ms"]:.1f} ms  ({esc(row["dropouts"])})</text>')
        y += 42

    lines.append(f'  <line x1="0" y1="288" x2="880" y2="288" stroke="{t["rule"]}" stroke-width="1"/>')
    lines.append(f'  <text x="0" y="307" class="s" font-size="11" fill="{t["subtle"]}">{esc(gc["heavy_gc_note"])}</text>')
    lines.append("</svg>\n")
    return "\n".join(lines)


def render_cpu(t: dict[str, str]) -> str:
    cpu = DATA["cpu_scaling"]
    max_us = 1200.0
    x0, chart_w = 248.0, 500.0
    scale = chart_w / max_us
    bx = x0 + cpu["budget_us"] * scale

    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 344" width="880" height="344" role="img" aria-label="Rust DSP Core Latency Benchmark">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};font-variant-numeric:tabular-nums;}}</style>',
        f'  <text x="0" y="20" class="s" font-size="14" font-weight="700" fill="{t["ink"]}">Rust DSP Core — Render Time per 256-Frame Block (5,333 µs Period)</text>',
        f'  <text x="0" y="38" class="s" font-size="11.5" fill="{t["subtle"]}">Single core · 20,000 release blocks · 0 heap allocations · linker-proven panic-free</text>',
        # Clean minimal legend top right
        f'  <rect x="706" y="10" width="10" height="10" rx="1.5" fill="{t["bar_p50"]}"/>',
        f'  <text x="722" y="19" class="s" font-size="11" fill="{t["muted"]}">p50 median</text>',
        f'  <rect x="798" y="10" width="10" height="10" rx="1.5" fill="{t["bar_p99"]}"/>',
        f'  <text x="814" y="19" class="s" font-size="11" fill="{t["muted"]}">p99 CPU</text>',
        f'  <line x1="0" y1="50" x2="880" y2="50" stroke="{t["rule"]}" stroke-width="1"/>',
    ]

    for us in (0, 300, 600, 900, 1200):
        gx = x0 + us * scale
        stroke = t["rule"] if us == 0 else t["grid"]
        lines.append(f'  <line x1="{gx:.1f}" y1="68" x2="{gx:.1f}" y2="246" stroke="{stroke}" stroke-width="1"/>')
        lines.append(f'  <text x="{gx:.1f}" y="264" text-anchor="middle" class="m" font-size="10.5" fill="{t["subtle"]}">{us} µs</text>')

    lines.append(f'  <line x1="{bx:.1f}" y1="68" x2="{bx:.1f}" y2="246" stroke="{t["accent"]}" stroke-width="1" stroke-dasharray="3 3" opacity="0.8"/>')
    lines.append(f'  <text x="{bx + 5:.1f}" y="77" class="m" font-size="10" fill="{t["accent"]}">800 µs Gate N2 target</text>')

    y = 92
    for row in cpu["rows"]:
        w50 = row["p50_us"] * scale
        w99 = row["p99_us"] * scale
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 12}" text-anchor="end" class="s" font-size="12.5" font-weight="600" fill="{t["ink"]}">{esc(row["label"])}</text>')
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 27}" text-anchor="end" class="s" font-size="10.5" fill="{t["subtle"]}">{esc(row["sub"])}</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 1}" width="{w50:.1f}" height="12" rx="1.5" fill="{t["bar_p50"]}"/>')
        lines.append(f'  <text x="{x0 + w50 + 8:.1f}" y="{y + 11}" class="m" font-size="11" font-weight="600" fill="{t["ink"]}">{row["p50_us"]} µs ({esc(row["core_pct"])})</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 17}" width="{w99:.1f}" height="12" rx="1.5" fill="{t["bar_p99"]}"/>')
        lines.append(f'  <text x="{x0 + w99 + 8:.1f}" y="{y + 27}" class="m" font-size="11" font-weight="600" fill="{t["accent"]}">{row["p99_us"]} µs</text>')
        y += 52

    # Clean Tufte bottom summary strip (hairline separated, zero card boxes!)
    lines.append(f'  <line x1="0" y1="282" x2="880" y2="282" stroke="{t["rule"]}" stroke-width="1"/>')
    col_w = 880 / len(cpu["summary"])
    for idx, item in enumerate(cpu["summary"]):
        cx = idx * col_w
        if idx > 0:
            lines.append(f'  <line x1="{cx - 10:.1f}" y1="294" x2="{cx - 10:.1f}" y2="334" stroke="{t["rule"]}" stroke-width="1"/>')
        lines.append(f'  <text x="{cx:.1f}" y="306" class="s" font-size="10.5" fill="{t["subtle"]}">{esc(item["k"])}</text>')
        val_c = t["accent"] if idx == 0 else t["ink"]
        lines.append(f'  <text x="{cx:.1f}" y="328" class="m" font-size="16" font-weight="700" fill="{val_c}">{esc(item["v"])}</text>')

    lines.append("</svg>\n")
    return "\n".join(lines)


def render_arch(t: dict[str, str]) -> str:
    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 308" width="880" height="308" role="img" aria-label="Unity-Klang Threading and DSP Architecture">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};}}</style>',
        # Layer 1: Unity Managed Control Plane
        f'  <text x="0" y="14" class="m" font-size="10.5" font-weight="600" fill="{t["subtle"]}">01 · UNITY CONTROL PLANE  (MONO · IL2CPP · UNITY 7 CORECLR)</text>',
        f'  <rect x="0" y="24" width="282" height="74" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1"/>',
        f'  <text x="14" y="45" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">Klang Studio (UI Toolkit)</text>',
        f'  <text x="14" y="64" class="s" font-size="11.5" fill="{t["muted"]}">Events · 16×16 Matrix · Mixer · Music · Profiler</text>',
        f'  <text x="14" y="83" class="m" font-size="10" fill="{t["subtle"]}">Git-diffable SOs → .klangbank</text>',

        f'  <rect x="299" y="24" width="282" height="74" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1"/>',
        f'  <text x="313" y="45" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">Zero-Alloc C# Gameplay API</text>',
        f'  <text x="313" y="64" class="s" font-size="11.5" fill="{t["muted"]}">IKlangEngine · KlangId · KlangResult&lt;T&gt;</text>',
        f'  <text x="313" y="83" class="m" font-size="10" fill="{t["subtle"]}">IK footsteps · Physics impact &amp; scrape</text>',

        f'  <rect x="598" y="24" width="282" height="74" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1"/>',
        f'  <text x="612" y="45" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">Burst Acoustic Scanner</text>',
        f'  <text x="612" y="64" class="s" font-size="11.5" fill="{t["muted"]}">61-ray multi-hit geometry probe (22.1 µs)</text>',
        f'  <text x="612" y="83" class="m" font-size="10" fill="{t["subtle"]}">Auto occlusion · transmission · room size</text>',

        # Connectors
        f'  <line x1="141" y1="98" x2="141" y2="124" stroke="{t["rule"]}" stroke-width="1.2"/>',
        f'  <line x1="440" y1="98" x2="440" y2="124" stroke="{t["accent"]}" stroke-width="1.5"/>',
        f'  <line x1="739" y1="98" x2="739" y2="124" stroke="{t["rule"]}" stroke-width="1.2"/>',

        # Layer 2: Lock-Free C ABI Boundary
        f'  <rect x="0" y="124" width="880" height="44" rx="4" fill="{t["accent_bg"]}" stroke="{t["accent"]}" stroke-width="1.2"/>',
        f'  <text x="16" y="143" class="m" font-size="11.5" font-weight="700" fill="{t["accent"]}">LOCK-FREE SPSC RING + BLITTABLE C ABI  (libaudioplugin_klang · 52 exports)</text>',
        f'  <text x="16" y="159" class="s" font-size="11" fill="{t["muted"]}">Unity C++ Audio Mixer thread never attaches to the managed runtime — 0/10 GC dropouts</text>',

        f'  <line x1="440" y1="168" x2="440" y2="194" stroke="{t["accent"]}" stroke-width="1.5"/>',

        # Layer 3: Native Rust SIMD Audio Plane
        f'  <text x="0" y="206" class="m" font-size="10.5" font-weight="600" fill="{t["subtle"]}">02 · NATIVE RUST SIMD AUDIO PLANE  (0 B ALLOC · NO-PANIC PROVEN · 64-FRAME QUANTUM)</text>',
    ]

    cols = [
        ("Voice Pool", "512 virtual / 64–128 real", "Priority steal · resample"),
        ("Physical Foley", "16×16 modal resonators", "Friction · fluid · gibberish"),
        ("3D Spatial", "Binaural HRTF · Doppler", "6 early refl · occlusion"),
        ("Music & Voice", "Beat/bar/stem (0 drift)", "SPSC PCM · radio FX"),
        ("Mixer & Rack", "Buses · ducking · snaps", "EQ · Comp · FDN-8 · Limiter"),
    ]
    cw = 166
    gap = 12.5
    for idx, (title, l1, l2) in enumerate(cols):
        cx = idx * (cw + gap)
        lines.append(f'  <rect x="{cx:.1f}" y="216" width="{cw}" height="78" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1"/>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="238" class="s" font-size="12.5" font-weight="700" fill="{t["ink"]}">{esc(title)}</text>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="258" class="s" font-size="11" fill="{t["muted"]}">{esc(l1)}</text>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="276" class="s" font-size="11" fill="{t["subtle"]}">{esc(l2)}</text>')

    lines.append("</svg>\n")
    return "\n".join(lines)


def main() -> int:
    check_only = "--check" in sys.argv
    OUT.mkdir(parents=True, exist_ok=True)
    outputs = {}
    for mode, palette in THEMES.items():
        outputs[OUT / f"bench-gc-{mode}.svg"] = render_gc(palette)
        outputs[OUT / f"bench-cpu-{mode}.svg"] = render_cpu(palette)
        outputs[OUT / f"arch-{mode}.svg"] = render_arch(palette)

    dirty = []
    for path, content in outputs.items():
        if check_only:
            if not path.exists() or path.read_text(encoding="utf-8") != content:
                dirty.append(path.name)
        else:
            path.write_text(content, encoding="utf-8")

    if check_only and dirty:
        print(f"Out-of-date SVG docs: {', '.join(dirty)}. Run scripts/update-docs.sh", file=sys.stderr)
        return 1
    print("Generated" if not check_only else "Verified", len(outputs), "Swiss-editorial SVGs.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
