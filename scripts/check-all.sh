#!/usr/bin/env bash
if [ -n "${ZSH_VERSION:-}" ]; then exec bash "$0" "$@"; fi
set -euo pipefail
cd "$(dirname "$0")/.."

full=false
edit=false
play=false
package_only=false
for arg in "$@"; do
  case "$arg" in
    --fast) full=false ;;
    --full) full=true ;;
    --unity) edit=true ;;
    --playmode) play=true ;;
    --package) package_only=true ;;
    -h|--help)
      echo "Usage: scripts/check-all.sh [--fast | --full] [--unity] [--playmode]"
      echo "  --fast      Clippy, workspace tests and serialized release RT allocation tests (default)"
      echo "  --full      Also build native plugins, validate the UPM package and verify the Foley WAVs"
      echo "  --unity     Build plugins and run Unity EditMode tests"
      echo "  --playmode  Build plugins and run Unity PlayMode tests"
      echo "  --package   Only validate the UPM package and host manifest"
      exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

package=Packages/com.kwanjoong.klang
project=unity-test-project

check_package() {
  "${PYTHON:-python3}" - "$package" "$project" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import re
import sys

package, project = map(Path, sys.argv[1:])

def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as error:
        sys.exit(f"{path}: {error}")

manifest = read_json(project / "Packages/manifest.json")
info = read_json(package / "package.json")
version = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
if info.get("name") != package.name or not re.fullmatch(version, info.get("version", "")):
    sys.exit("Invalid Klang package name or version in package.json")
if manifest["dependencies"].get(package.name) != f"file:../../{package.as_posix()}":
    sys.exit("The test host must reference the local Klang package")
if package.name not in manifest.get("testables", []):
    sys.exit("Klang is missing from the test host's testables")

if os.environ.get("GITHUB_REF_TYPE") == "tag" and os.environ.get("GITHUB_REF_NAME") != "v" + info["version"]:
    sys.exit(f"Tag must match package version v{info['version']}")
for source, name in [("LICENSE", "LICENSE.md"), ("Third-Party Notices.txt", "Third-Party Notices.txt")]:
    target = package / name
    if not target.is_file() or not target.stat().st_size or target.read_bytes() != Path(source).read_bytes():
        sys.exit(f"Missing or stale legal file: {target}")

desktop = {
    "macOS": ("libaudioplugin_klang.dylib", "klang-bake"),
    "Linux": ("libaudioplugin_klang.so", "klang-bake"),
    "Windows": ("audioplugin_klang.dll", "klang-bake.exe"),
}
# The Git package includes the Mac pair. CI also checks the current runner's pair.
# The release assembly requires all three, including tools Unity skips under Tools~.
for platform, (library, tool) in desktop.items():
    plugin = package / "Runtime/Plugins" / platform / library
    baker = package / "Editor/Tools~" / platform / tool
    if (platform == "macOS" or os.environ.get("KLANG_DESKTOP") in ("all", platform)
            or plugin.parent.exists() or baker.parent.exists()):
        for artifact in (plugin, baker):
            if not artifact.is_file() or artifact.stat().st_size == 0:
                sys.exit(f"Missing desktop artifact: {artifact}")
        if platform != "Windows" and os.name != "nt" and not os.access(baker, os.X_OK):
            sys.exit(f"Baker is not executable: {baker}")
        print(f"Verified {platform} plugin and baker")

audio = package / "Samples~/FoleyPlayground/Audio"
assets = read_json(audio / "CORPUS_MANIFEST.json")["assets"]
if len(assets) != 57 or {row["file"] for row in assets} != {p.name for p in audio.glob("*.wav")}:
    sys.exit("Foley Playground must contain the 57 manifest WAVs")
for row in assets:
    wav = audio / row["file"]
    if hashlib.sha256(wav.read_bytes()).hexdigest() != row["sha256"]:
        sys.exit(f"Corpus hash mismatch: {wav}")

# Unity ignores hidden and ~ folders. A macOS bundle is a single imported asset.
guids = {}
errors = []
for path in sorted(package.rglob("*")):
    parts = path.relative_to(package).parts
    if any(p.startswith(".") or p.endswith("~") for p in parts):
        continue
    if any(p.endswith(".bundle") for p in parts[:-1]):
        continue
    if path.suffix == ".meta":
        if not path.with_suffix("").exists():
            errors.append(f"Orphaned {path}")
        continue
    if path.suffix in (".json", ".asmdef", ".asmref"):
        read_json(path)
    meta = Path(str(path) + ".meta")
    if not meta.is_file():
        errors.append(f"Missing {meta}")
        continue
    data = meta.read_text(encoding="utf-8-sig")
    if path.is_dir() and path.suffix != ".bundle" and "folderAsset: yes" not in data:
        errors.append(f"Invalid folder metadata in {meta}")
    keys = re.findall(r"^guid: ([0-9a-fA-F]{32})$", data, re.M)
    if len(keys) != 1 or keys[0] == "0" * 32:
        errors.append(f"Invalid GUID in {meta}")
        continue
    guid = keys[0].lower()
    if guid in guids:
        errors.append(f"Duplicate GUID in {meta} and {guids[guid]}")
    guids[guid] = meta
    if path.suffix in (".dylib", ".so", ".dll", ".bundle") and "PluginImporter:" not in data:
        errors.append(f"Missing PluginImporter in {meta}")
    if path.name.startswith(("libaudioplugin_", "audioplugin_")) and "isPreloaded: 1" not in data:
        errors.append(f"Missing audio plugin preload in {meta}")
if errors:
    sys.exit("\n".join(errors))
print(f"Verified {package.name} {info['version']} and {len(guids)} Unity asset GUIDs")
PY
}

if $package_only; then
  [[ $# == 1 ]] || { echo "Use --package by itself" >&2; exit 2; }
  check_package
  exit 0
fi

[[ -f native/Cargo.toml ]] || { echo "Missing native/Cargo.toml" >&2; exit 1; }
results=$(mktemp)
trap 'rm -f "$results"' EXIT
(
  cd native
  # Isolate the portable graph before host dependencies unify Cargo features.
  cargo check --locked -p klang-core --no-default-features
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace
  # Run single-threaded to avoid unrelated allocations contaminating allocator counts.
  cargo test --locked --workspace --release --color never "${KLANG_RT_TEST:-alloc}" -- \
    --test-threads=1 --format pretty | tee "$results"
)
# Rust also reports success when a filter selects nothing. Require an actual
# passing zero-allocation test, not e.g. an unrelated allocator unit test.
rt_name='(zero_|no_|never_|without_|does_not_)(heap_)?alloc|alloc[a-z]*_(nothing|zero|free)|rt_alloc'
if [[ -n "${KLANG_RT_TEST:-}" ]]; then rt_name='.'; fi
if ! grep -Eq "^test .*($rt_name).* \.\.\. ok" "$results"; then
  echo "No RT allocation test passed. Set KLANG_RT_TEST to the Rust zero-allocation test name." >&2
  exit 1
fi

if $full || $edit || $play; then
  scripts/build-native.sh --tools
fi
if $full; then
  check_package
  "${PYTHON:-python3}" tools/audio_verify.py "$package/Samples~/FoleyPlayground/Audio" --json
fi

run_unity_tests() {
  local output="$PWD/$project/Logs/$1.xml"
  mkdir -p "$project/Logs"
  rm -f "$output"
  # With a graphics device, so that the window tests run too. On a machine without one:
  # KLANG_UNITY_ARGS=-nographics
  local extra=()
  if [[ -n "${KLANG_UNITY_ARGS:-}" ]]; then read -ra extra <<< "$KLANG_UNITY_ARGS"; fi
  unity test "$PWD/$project" --mode "$1" --output "$output" --timeout 900 ${extra[@]+-- "${extra[@]}"}
  "${PYTHON:-python3}" - "$output" <<'PY'
import sys
import xml.etree.ElementTree as ET

result = ET.parse(sys.argv[1]).getroot()
# Unity calls the whole run "Skipped" as soon as one test ignores itself, so count the cases.
cases = list(result.iter("test-case"))
passed = sum(case.get("result") == "Passed" for case in cases)
failed = [case for case in cases if case.get("result") not in ("Passed", "Skipped")]
skipped = [case for case in cases if case.get("result") == "Skipped"]
reasons = {case.get("fullname"): (case.findtext("reason/message") or "").strip() for case in skipped}
for name, reason in reasons.items():
    print(f"Skipped {name}: {reason}")
if failed or passed == 0:
    sys.exit(f"{len(failed)} of {len(cases)} tests failed in {sys.argv[1]}: " + ", ".join(c.get("fullname") for c in failed))
# A gate that could not load the engine has not been run.
silent = [name for name, reason in reasons.items() if "audioplugin_klang" in reason]
if silent:
    sys.exit(f"{len(silent)} tests skipped because the native library is missing: " + ", ".join(silent))
print(f"{passed} passed, {len(skipped)} skipped, 0 failed")
PY
}
if $edit; then run_unity_tests EditMode; fi
if $play; then run_unity_tests PlayMode; fi
