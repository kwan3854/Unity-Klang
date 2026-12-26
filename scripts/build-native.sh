#!/usr/bin/env bash
# Build from the checkout containing this script, even when called from elsewhere.
if [ -n "${ZSH_VERSION:-}" ]; then exec bash "$0" "$@"; fi
set -euo pipefail
cd "$(dirname "$0")/.."

check=false
universal=false
for arg in "$@"; do
  case "$arg" in
    --check) check=true ;;
    --universal) universal=true ;;
    -h|--help)
      echo "Usage: scripts/build-native.sh [--check] [--universal]"
      echo "Run Clippy and tests first with --check. --universal requires both macOS Rust targets."
      exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

[[ -f native/Cargo.toml ]] || { echo "Missing native/Cargo.toml" >&2; exit 1; }
[[ -f Packages/com.kwanjoong.klang/package.json ]] || { echo "Missing Klang UPM package" >&2; exit 1; }
host=$(rustc -vV | tr -d '\r' | awk '/^host:/ {print $2}')
targets=("$host")
if $universal; then
  [[ "$host" == *-apple-darwin ]] || { echo "--universal requires macOS" >&2; exit 2; }
  targets=(aarch64-apple-darwin x86_64-apple-darwin)
  for target in "${targets[@]}"; do
    if [[ ! -d "$(rustc --target "$target" --print target-libdir)" ]]; then
      echo "Missing macOS Rust target. Run: rustup target add $target" >&2
      exit 1
    fi
  done
fi

# Cargo reports actual cdylib paths, including custom [lib] names and CARGO_TARGET_DIR.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(
  cd native
  if $check; then
    cargo clippy --workspace -- -D warnings
    cargo test --workspace
  fi
  export CARGO_PROFILE_RELEASE_STRIP=symbols
  for target in "${targets[@]}"; do
    flags=(--release --target "$target" --message-format=json-render-diagnostics)
    cargo build --workspace "${flags[@]}" > "$work/$target.jsonl"
    # The bridge can be an independent workspace during bring-up.
    if [[ -f klang-unity-plugin/Cargo.toml ]] && ! grep -Eq 'klang-unity-plugin[/\\]+Cargo\.toml' "$work/$target.jsonl"; then
      cargo build --manifest-path klang-unity-plugin/Cargo.toml "${flags[@]}" >> "$work/$target.jsonl"
    fi
  done
)

"${PYTHON:-python3}" - "$work" "${targets[@]}" <<'PY'
import json
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import uuid

work = Path(sys.argv[1])
targets = sys.argv[2:]
host = targets[0]
if host.endswith("-apple-darwin"):
    platform, editor_os, player, prefix, ext = "macOS", "OSX", "OSXUniversal", "lib", ".dylib"
elif host.startswith("x86_64-unknown-linux-"):
    platform, editor_os, player, prefix, ext = "Linux", "Linux", "Linux64", "lib", ".so"
elif host.startswith("x86_64-pc-windows-"):
    platform, editor_os, player, prefix, ext = "Windows", "Windows", "Win64", "", ".dll"
else:
    sys.exit(f"Unsupported Unity desktop target: {host}")

cpu = "ARM64" if host.startswith("aarch64-") else "x86_64"
if len(targets) == 2:
    cpu = "AnyCPU"

runtime = Path("Packages/com.kwanjoong.klang/Runtime")
plugins = runtime / "Plugins" / platform
libraries = {"klang-ffi": "klang_ffi"}
if Path("native/klang-unity-plugin/Cargo.toml").exists():
    libraries["klang-unity-plugin"] = "audioplugin_klang"

artifacts = {crate: [] for crate in libraries}
for target in targets:
    for line in (work / f"{target}.jsonl").read_text(encoding="utf-8").splitlines():
        item = json.loads(line)
        if item["reason"] != "compiler-artifact" or "cdylib" not in item["target"]["crate_types"]:
            continue
        crate = Path(item["manifest_path"]).parent.name
        if crate in libraries:
            artifacts[crate].extend(f for f in item["filenames"] if f.endswith(ext))
for crate, paths in artifacts.items():
    if len(paths) != len(targets):
        sys.exit(f"Expected one {ext} per target from native/{crate}, got {paths}")

def write_meta(path, body):
    meta = Path(str(path) + ".meta")
    if meta.exists():
        match = re.search(r"^guid: ([0-9a-fA-F]{32})$", meta.read_text(), re.M)
        if not match:
            sys.exit(f"Invalid GUID in {meta}")
        guid = match[1]
    else:
        guid = uuid.uuid5(uuid.NAMESPACE_URL, path.as_posix()).hex
    meta.write_bytes(f"fileFormatVersion: 2\nguid: {guid}\n{body}".encode("utf-8"))

def plugin_meta(path, preload=False, enabled=True):
    write_meta(path, f"""PluginImporter:
  externalObjects: {{}}
  serializedVersion: 2
  iconMap: {{}}
  executionOrder: {{}}
  defineConstraints: []
  isPreloaded: {int(preload)}
  isOverridable: 0
  isExplicitlyReferenced: 0
  validateReferences: 1
  platformData:
  - first:
      Any:
    second:
      enabled: 0
      settings: {{}}
  - first:
      Editor: Editor
    second:
      enabled: {int(enabled)}
      settings:
        CPU: {cpu}
        DefaultValueInitialized: true
        OS: {editor_os}
  - first:
      Standalone: {player}
    second:
      enabled: {int(enabled)}
      settings:
        CPU: {cpu}
""")

for directory in (runtime, plugins.parent, plugins):
    directory.mkdir(exist_ok=True)
    if not directory.with_suffix(".meta").exists():
        write_meta(directory, "folderAsset: yes\nDefaultImporter: {}\n")

def sign(path):
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", path], check=True)

for crate, name in libraries.items():
    dest = plugins / f"{prefix}{name}{ext}"
    sources = artifacts[crate]
    if len(targets) == 2:
        subprocess.run(["lipo", "-create", *sources, "-output", dest], check=True)
    else:
        shutil.copy2(sources[0], dest)
    if platform == "macOS":
        sign(dest)
    # Unity scans audioplugin_* at startup. Only the SDK bridge needs preload=true.
    bridge = crate == "klang-unity-plugin"
    plugin_meta(dest, preload=bridge)
    print(f"Staged {dest} ({cpu})")
    if bridge and platform == "macOS":
        # Alternate packaging for bundle consumers. Never register the same effects twice.
        bundle = plugins / "AudioPluginKlang.bundle"
        contents = bundle / "Contents"
        (contents / "MacOS").mkdir(parents=True, exist_ok=True)
        shutil.copy2(dest, contents / "MacOS/AudioPluginKlang")
        with (contents / "Info.plist").open("wb") as plist:
            plistlib.dump(dict(CFBundleExecutable="AudioPluginKlang", CFBundlePackageType="BNDL",
                               CFBundleIdentifier="com.kwanjoong.klang.AudioPluginKlang"), plist)
        sign(bundle)
        plugin_meta(bundle, enabled=False)
        print(f"Staged {bundle} (alternate, disabled)")
PY
