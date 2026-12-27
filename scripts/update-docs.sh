#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECK_ONLY=0
WITH_UNITY=0

for arg in "$@"; do
  case "$arg" in
    --check) CHECK_ONLY=1 ;;
    --unity) WITH_UNITY=1 ;;
    *) echo "Usage: $0 [--check] [--unity]" >&2; exit 2 ;;
  esac
done

cd "$ROOT"

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  python3 scripts/gen-bench-svgs.py --check
  python3 - <<'PY'
import json, pathlib, re, sys
pkg = json.loads(pathlib.Path("Packages/com.kwanjoong.klang/package.json").read_text())
bench = json.loads(pathlib.Path("docs/benchmarks.json").read_text())
if pkg["version"] != bench["version"]:
    sys.exit("Package and benchmark versions differ")
for md in ("README.md", "README-KR.md"):
    text = pathlib.Path(md).read_text()
    for img in re.findall(r'(?:src|srcset)="(docs/images/[^"]+)"', text):
        if not pathlib.Path(img).exists():
            print(f"{md}: missing image {img}", file=sys.stderr)
            sys.exit(1)
print(f"Docs sync check passed (package={pkg['version']}, bench={bench['version']}).")
PY
  exit 0
fi

# 1. Regenerate Light/Dark Swiss SVG benchmark & architecture diagrams from docs/benchmarks.json
python3 scripts/gen-bench-svgs.py

# 2. Optionally re-capture fresh Klang Studio UI Toolkit screenshots via Unity headless
if [[ "$WITH_UNITY" -eq 1 ]]; then
  echo "Recapturing Klang Studio screenshots via Unity..."
  KLANG_STUDIO_CAPTURE_DIR="$ROOT/docs/images" \
    unity test "$ROOT/unity-test-project" --test-platform EditMode --test-filter KlangStudioCaptureTests
fi

echo "Docs assets refreshed cleanly."
