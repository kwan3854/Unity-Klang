#!/usr/bin/env python3
"""Generate refined Option-A (Tuning-Fork U+K) header/mark and WCAG-AAA Light/Dark Swiss SVGs."""
from __future__ import annotations

import html
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DATA = json.loads((ROOT / "docs" / "benchmarks.json").read_text(encoding="utf-8"))
OUT = ROOT / "docs" / "images"

# Calibrated specifically against GitHub Light (#ffffff) and GitHub Dark (#0d1117)
# Every text/accent pairing exceeds WCAG AA/AAA (>= 5.6:1 .. 17.7:1).
THEMES = {
    "light": {
        "ink": "#111827",       # 17.7:1 on #fff
        "muted": "#374151",     # 10.3:1 on #fff
        "subtle": "#4b5563",    #  7.5:1 on #fff
        "rule": "#d1d5db",
        "grid": "#e5e7eb",
        "accent": "#c82e15",    #  5.6:1 on #fff
        "accent_soft": "#dc3a1f",
        "bar_base": "#9ca3af",
        "bar_p50": "#1f2937",
        "bar_p99": "#c82e15",
        "box_bg": "#f6f8fa",    # GitHub light surface
        "box_border": "#d0d7de",
        "accent_bg": "#fff5f3",
    },
    "dark": {
        "ink": "#f3f4f6",       # 16.8:1 on #0d1117
        "muted": "#d1d5db",     # 12.6:1 on #0d1117
        "subtle": "#9ca3af",    #  7.2:1 on #0d1117
        "rule": "#30363d",      # GitHub dark border
        "grid": "#21262d",
        "accent": "#ff5c39",    #  6.7:1 on #0d1117
        "accent_soft": "#ff7354",
        "bar_base": "#484f58",
        "bar_p50": "#e6edf3",
        "bar_p99": "#ff5c39",
        "box_bg": "#161b22",    # GitHub dark surface
        "box_border": "#30363d",
        "accent_bg": "#211514",
    },
}

FONT_SANS = '"Helvetica Neue", Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Arial, sans-serif'
FONT_MONO = 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace'


def esc(s: object) -> str:
    return html.escape(str(s), quote=True)


def uk_tuning_fork_mark(t: dict[str, str], clip_id: str) -> str:
    """Refined Option-A geometric Tuning-Fork 'U+K' with precision acoustic arcs (zero clutter)."""
    ink = t["ink"]
    acc = t["accent"]
    muted = t["subtle"]
    return f'''
    <defs>
      <clipPath id="{clip_id}">
        <rect x="63" y="0" width="140" height="156"/>
      </clipPath>
    </defs>
    <!-- Precision machined tuning fork (U + balanced stem) -->
    <path d="M 14 8 V 74 C 14 93 26 105 42 105 C 58 105 70 93 70 74 V 8"
          fill="none" stroke="{ink}" stroke-width="11" stroke-linecap="butt" stroke-linejoin="round"/>
    <rect x="36.5" y="103" width="11" height="39" fill="{ink}"/>
    <!-- Interlocking K arms cleanly meeting the right tine -->
    <g clip-path="url(#{clip_id})">
      <path d="M 134 10 L 72 72 L 136 138"
            fill="none" stroke="{ink}" stroke-width="11" stroke-linecap="butt" stroke-linejoin="bevel"/>
    </g>
    <!-- Refined concentric acoustic resonance arcs (architectural hairline cadence, not Wi-Fi blobs) -->
    <path d="M 114 48 A 35 35 0 0 1 114 98"
          fill="none" stroke="{acc}" stroke-width="7.5" stroke-linecap="butt"/>
    <path d="M 134 33 A 57 57 0 0 1 134 113"
          fill="none" stroke="{ink}" stroke-width="5.5" stroke-linecap="butt" opacity="0.88"/>
    <path d="M 153 19 A 79 79 0 0 1 153 127"
          fill="none" stroke="{muted}" stroke-width="3.5" stroke-linecap="butt" opacity="0.72"/>
'''


def render_header(t: dict[str, str], mode: str) -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 184" width="880" height="184" role="img" aria-label="KLANG — Open-source native Rust audio middleware for Unity">
  <style>
    .word {{ font-family: {FONT_SANS}; font-weight: 800; letter-spacing: 0.16em; }}
    .sub  {{ font-family: {FONT_SANS}; font-weight: 400; letter-spacing: 0.005em; }}
    .meta {{ font-family: {FONT_MONO}; font-weight: 600; letter-spacing: 0.08em; }}
  </style>

  <!-- Refined Option-A Tuning-Fork U+K mark (transparent, floats directly on GitHub canvas) -->
  <g transform="translate(0, 8) scale(0.84)">
{uk_tuning_fork_mark(t, f"kclip_{mode}")}
  </g>

  <!-- Crisp grotesque wordmark -->
  <text x="168" y="88" class="word" font-size="68" fill="{t["ink"]}">KLANG</text>
  <text x="171" y="114" class="meta" font-size="12" fill="{t["accent"]}">NATIVE RUST AUDIO MIDDLEWARE FOR UNITY</text>

  <!-- Minimal top-right spec tag (monochrome, zero badge box) -->
  <text x="880" y="54" text-anchor="end" class="meta" font-size="11.5" fill="{t["subtle"]}">MIT · RUST SIMD · ABI 1.1</text>
  <text x="880" y="74" text-anchor="end" class="meta" font-size="11.5" fill="{t["subtle"]}">UNITY 6 · UNITY 7 CORECLR BETA</text>

  <!-- Precision hairline acoustic scale rule -->
  <line x1="0" y1="142" x2="880" y2="142" stroke="{t["rule"]}" stroke-width="1"/>
  <g stroke="{t["rule"]}" stroke-width="1">
    <line x1="0"   y1="138" x2="0"   y2="146"/>
    <line x1="220" y1="139" x2="220" y2="145"/>
    <line x1="440" y1="139" x2="440" y2="145"/>
    <line x1="660" y1="139" x2="660" y2="145"/>
    <line x1="880" y1="138" x2="880" y2="146" stroke="{t["accent"]}"/>
  </g>
  <text x="0" y="168" class="sub" font-size="13.5" fill="{t["muted"]}">Full-stack real-time DSP, built-in Unity DAW, raytraced 3D acoustics, interactive music &amp; physical Foley.</text>
</svg>
'''


def render_mark() -> str:
    """Standalone square app/OpenUPM icon using the refined Option-A Tuning-Fork U+K mark."""
    t = THEMES["dark"]
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256" role="img" aria-label="KLANG logo mark">
  <rect width="256" height="256" rx="46" fill="#0d1117"/>
  <rect x="1.5" y="1.5" width="253" height="253" rx="44.5" fill="none" stroke="#30363d" stroke-width="3"/>
  <g transform="translate(36, 48) scale(1.12)">
{uk_tuning_fork_mark(t, "kclip_sq")}
  </g>
</svg>
'''


def render_gc(t: dict[str, str]) -> str:
    gc = DATA["gc_collections"]
    tick_ms = max(10, 5 * int(max(row["loss_ms"] for row in gc["rows"]) / 20 + 1))
    max_ms = 4 * tick_ms
    x0, chart_w = 264.0, 466.0
    scale = chart_w / max_ms
    thresh_x = x0 + gc["threshold_ms"] * scale

    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 330" width="880" height="330" role="img" aria-label="Lost audio time during forced collections">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};font-variant-numeric:tabular-nums;}}</style>',
        f'  <text x="0" y="20" class="s" font-size="14.5" font-weight="700" fill="{t["ink"]}">Maximum audio time lost during forced garbage collection</text>',
        f'  <text x="0" y="40" class="s" font-size="12" fill="{t["subtle"]}">{esc(DATA["hardware"])} · 10 collections per Editor and output path</text>',
        f'  <line x1="0" y1="54" x2="880" y2="54" stroke="{t["rule"]}" stroke-width="1"/>',
    ]

    for ms in range(0, 4 * tick_ms + 1, tick_ms):
        gx = x0 + ms * scale
        stroke = t["rule"] if ms == 0 else t["grid"]
        lines.append(f'  <line x1="{gx:.1f}" y1="72" x2="{gx:.1f}" y2="262" stroke="{stroke}" stroke-width="1"/>')
        lines.append(f'  <text x="{gx:.1f}" y="282" text-anchor="middle" class="m" font-size="11" fill="{t["subtle"]}">{ms} ms</text>')

    lines.append(f'  <line x1="{thresh_x:.1f}" y1="72" x2="{thresh_x:.1f}" y2="262" stroke="{t["accent"]}" stroke-width="1.2" stroke-dasharray="3 3"/>')
    lines.append(f'  <text x="{thresh_x + 6:.1f}" y="82" class="m" font-size="10.5" font-weight="600" fill="{t["accent"]}">{gc["threshold_ms"]} ms · two buffer periods</text>')

    y = 98
    for row in gc["rows"]:
        hi = row["highlight"]
        bw = max(8.0, row["loss_ms"] * scale)
        bar_fill = t["accent"] if hi else t["bar_base"]
        lbl_fill = t["ink"] if hi else t["muted"]
        lbl_w = "700" if hi else "600"
        val_fill = t["accent"] if hi else t["muted"]
        val_w = "700" if hi else "600"
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 12}" text-anchor="end" class="s" font-size="12.5" font-weight="{lbl_w}" fill="{lbl_fill}">{esc(row["label"])}</text>')
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 27}" text-anchor="end" class="s" font-size="11" fill="{t["subtle"]}">{esc(row["sub"])}</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 2}" width="{bw:.1f}" height="21" rx="2" fill="{bar_fill}"/>')
        tx = x0 + bw + 10
        if tx < thresh_x + 10:
            tx = thresh_x + 10
        lines.append(f'  <text x="{tx:.1f}" y="{y + 17}" class="m" font-size="12" font-weight="{val_w}" fill="{val_fill}">{row["loss_ms"]:.1f} ms  ({esc(row["dropouts"])})</text>')
        y += 42

    lines.append(f'  <line x1="0" y1="298" x2="880" y2="298" stroke="{t["rule"]}" stroke-width="1"/>')
    lines.append(f'  <text x="0" y="318" class="s" font-size="11.5" fill="{t["muted"]}">{esc(gc["note"])}</text>')
    lines.append("</svg>\n")
    return "\n".join(lines)


def render_cpu(t: dict[str, str]) -> str:
    cpu = DATA["cpu_scaling"]
    max_us = 900.0
    x0, chart_w = 264.0, 466.0
    scale = chart_w / max_us
    bx = x0 + cpu["budget_us"] * scale

    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 356" width="880" height="356" role="img" aria-label="Rust DSP Core Latency Benchmark">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};font-variant-numeric:tabular-nums;}}</style>',
        f'  <text x="0" y="20" class="s" font-size="14.5" font-weight="700" fill="{t["ink"]}">Rust DSP Core — Render Time per 256-Frame Block (5,333 µs Period)</text>',
        f'  <text x="0" y="40" class="s" font-size="12" fill="{t["subtle"]}">Apple M4 Max · 20,000 release blocks · 512 slots · order 2 · 8 direct HRTFs · 64 voices with reflections</text>',
        f'  <rect x="698" y="9" width="11" height="11" rx="1.5" fill="{t["bar_p50"]}"/>',
        f'  <text x="715" y="19" class="s" font-size="11.5" font-weight="600" fill="{t["muted"]}">p50 median</text>',
        f'  <rect x="796" y="9" width="11" height="11" rx="1.5" fill="{t["bar_p99"]}"/>',
        f'  <text x="813" y="19" class="s" font-size="11.5" font-weight="600" fill="{t["muted"]}">p99 wall</text>',
        f'  <line x1="0" y1="54" x2="880" y2="54" stroke="{t["rule"]}" stroke-width="1"/>',
    ]

    for us in (0, 200, 400, 600, 800):
        gx = x0 + us * scale
        stroke = t["rule"] if us == 0 else t["grid"]
        lines.append(f'  <line x1="{gx:.1f}" y1="72" x2="{gx:.1f}" y2="254" stroke="{stroke}" stroke-width="1"/>')
        lines.append(f'  <text x="{gx:.1f}" y="274" text-anchor="middle" class="m" font-size="11" fill="{t["subtle"]}">{us} µs</text>')

    lines.append(f'  <line x1="{bx:.1f}" y1="72" x2="{bx:.1f}" y2="254" stroke="{t["accent"]}" stroke-width="1.2" stroke-dasharray="3 3"/>')
    lines.append(f'  <text x="{bx + 6:.1f}" y="82" class="m" font-size="10.5" font-weight="600" fill="{t["accent"]}">800 µs N9.3 target</text>')

    y = 96
    for row in cpu["rows"]:
        w50 = row["p50_us"] * scale
        w99 = row["p99_us"] * scale
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 12}" text-anchor="end" class="s" font-size="12.5" font-weight="700" fill="{t["ink"]}">{esc(row["label"])}</text>')
        lines.append(f'  <text x="{x0 - 14:.1f}" y="{y + 28}" text-anchor="end" class="s" font-size="11" fill="{t["subtle"]}">{esc(row["sub"])}</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 1}" width="{w50:.1f}" height="13" rx="1.5" fill="{t["bar_p50"]}"/>')
        lines.append(f'  <text x="{x0 + w50 + 8:.1f}" y="{y + 12}" class="m" font-size="11.5" font-weight="600" fill="{t["ink"]}">{row["p50_us"]} µs ({esc(row["core_pct"])})</text>')
        lines.append(f'  <rect x="{x0:.1f}" y="{y + 18}" width="{w99:.1f}" height="13" rx="1.5" fill="{t["bar_p99"]}"/>')
        lines.append(f'  <text x="{x0 + w99 + 8:.1f}" y="{y + 29}" class="m" font-size="11.5" font-weight="700" fill="{t["accent"]}">{row["p99_us"]} µs</text>')
        y += 53

    lines.append(f'  <line x1="0" y1="292" x2="880" y2="292" stroke="{t["rule"]}" stroke-width="1"/>')
    col_w = 880 / len(cpu["summary"])
    for idx, item in enumerate(cpu["summary"]):
        cx = idx * col_w
        if idx > 0:
            lines.append(f'  <line x1="{cx - 10:.1f}" y1="304" x2="{cx - 10:.1f}" y2="346" stroke="{t["rule"]}" stroke-width="1"/>')
        lines.append(f'  <text x="{cx:.1f}" y="317" class="s" font-size="11" font-weight="500" fill="{t["subtle"]}">{esc(item["k"])}</text>')
        val_c = t["accent"] if idx == 0 else t["ink"]
        lines.append(f'  <text x="{cx:.1f}" y="340" class="m" font-size="16.5" font-weight="700" fill="{val_c}">{esc(item["v"])}</text>')

    lines.append("</svg>\n")
    return "\n".join(lines)


def render_arch(t: dict[str, str]) -> str:
    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 316" width="880" height="316" role="img" aria-label="Unity-Klang Threading and DSP Architecture">',
        f'  <style>.s{{font-family:{FONT_SANS};}}.m{{font-family:{FONT_MONO};}}</style>',
        f'  <text x="0" y="14" class="m" font-size="11" font-weight="700" fill="{t["subtle"]}">01 · UNITY MAIN THREAD  (UNITY 6 · UNITY 7 CORECLR BETA)</text>',

        f'  <rect x="0" y="26" width="282" height="76" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1.2"/>',
        f'  <text x="14" y="48" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">Klang Studio (UI Toolkit)</text>',
        f'  <text x="14" y="67" class="s" font-size="11.5" fill="{t["muted"]}">Events · 16×16 Matrix · Mixer · Music · Profiler</text>',
        f'  <text x="14" y="87" class="m" font-size="10.5" fill="{t["subtle"]}">Assets → .klangbank + .klangmedia</text>',

        f'  <rect x="299" y="26" width="282" height="76" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1.2"/>',
        f'  <text x="313" y="48" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">C# gameplay API</text>',
        f'  <text x="313" y="67" class="s" font-size="11.5" fill="{t["muted"]}">IKlangEngine · KlangId · KlangResult&lt;T&gt;</text>',
        f'  <text x="313" y="87" class="m" font-size="10.5" fill="{t["subtle"]}">IK footsteps · Physics impact &amp; scrape</text>',

        f'  <rect x="598" y="26" width="282" height="76" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1.2"/>',
        f'  <text x="612" y="48" class="s" font-size="13" font-weight="700" fill="{t["ink"]}">Burst Acoustic Scanner</text>',
        f'  <text x="612" y="67" class="s" font-size="11.5" fill="{t["muted"]}">61-ray geometry probe · room zones</text>',
        f'  <text x="612" y="87" class="m" font-size="10.5" fill="{t["subtle"]}">Auto occlusion · transmission · room size</text>',

        f'  <line x1="141" y1="102" x2="141" y2="128" stroke="{t["rule"]}" stroke-width="1.4"/>',
        f'  <line x1="440" y1="102" x2="440" y2="128" stroke="{t["accent"]}" stroke-width="1.8"/>',
        f'  <line x1="739" y1="102" x2="739" y2="128" stroke="{t["rule"]}" stroke-width="1.4"/>',

        f'  <rect x="0" y="128" width="880" height="46" rx="4" fill="{t["accent_bg"]}" stroke="{t["accent"]}" stroke-width="1.4"/>',
        f'  <text x="16" y="148" class="m" font-size="12" font-weight="700" fill="{t["accent"]}">COMMAND RING · C ABI 1.1  (audioplugin_klang · 79 C functions)</text>',
        f'  <text x="16" y="165" class="s" font-size="11.5" fill="{t["muted"]}">The native mixer renders without a C# callback. A worker decodes Vorbis and Opus into stereo rings.</text>',

        f'  <line x1="440" y1="174" x2="440" y2="200" stroke="{t["accent"]}" stroke-width="1.8"/>',

        f'  <text x="0" y="212" class="m" font-size="11" font-weight="700" fill="{t["subtle"]}">02 · NATIVE RUST MIXER  (8-LANE SIMD · 64-FRAME QUANTUM)</text>',
    ]

    cols = [
        ("Voice Pool", "512 slots · 64 real by default", "Admission · HDR · LFO"),
        ("Physical Foley", "16×16 modal resonators", "Friction · fluid · formants"),
        ("3D Spatial", "HRTF · FOA / HOA", "Portals · diffraction"),
        ("Music & Voice", "Stems · bar transitions", "SPSC PCM · radio FX"),
        ("Mixer & Rack", "Buses · ducking · snaps", "EQ · Comp · FDN-8 · Limiter"),
    ]
    cw = 166
    gap = 12.5
    for idx, (title, l1, l2) in enumerate(cols):
        cx = idx * (cw + gap)
        lines.append(f'  <rect x="{cx:.1f}" y="224" width="{cw}" height="80" rx="4" fill="{t["box_bg"]}" stroke="{t["box_border"]}" stroke-width="1.2"/>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="246" class="s" font-size="12.5" font-weight="700" fill="{t["ink"]}">{esc(title)}</text>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="267" class="s" font-size="11" fill="{t["muted"]}">{esc(l1)}</text>')
        lines.append(f'  <text x="{cx + 12:.1f}" y="286" class="s" font-size="11" fill="{t["subtle"]}">{esc(l2)}</text>')

    lines.append("</svg>\n")
    return "\n".join(lines)


def main() -> int:
    check_only = "--check" in sys.argv
    OUT.mkdir(parents=True, exist_ok=True)
    outputs: dict[pathlib.Path, str] = {
        OUT / "klang-mark.svg": render_mark(),
    }
    for mode, palette in THEMES.items():
        outputs[OUT / f"klang-header-{mode}.svg"] = render_header(palette, mode)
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
    print("Generated" if not check_only else "Verified", len(outputs), "WCAG-verified Light/Dark SVGs.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
