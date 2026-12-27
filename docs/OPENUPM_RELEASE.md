# Desktop release and OpenUPM

## Prepare the candidate

Use a single commit for the package, native libraries, editor tools and gate results. Check that the package version, workspace and member versions, lockfile, changelog and release tag agree. The product version is 0.2.0 and the native ABI is 1.1.

1. Run `bash scripts/build-native.sh --tools` and `bash scripts/check-all.sh --fast`. On macOS add `--universal` to require both Rust targets. Run `python3 scripts/verify-desktop.py macOS`, substituting `Linux` or `Windows` on the other runners.
2. Run the [native and Unity gates](SPEC_04_COMMERCIAL_UPGRADE.md#11-acceptance-gates), including `bash scripts/check-all.sh --unity --playmode`. Record the exact editor, backend, hardware, host load, failures and skipped checks. Keep the listening assessment separate.
3. Run `bash scripts/update-docs.sh --check` and `bash scripts/check-all.sh --package`. Compare the two notice files and the package copy of the MIT license. Check that new dependencies, recordings and the pinned Rust toolchain are covered.
4. Dispatch [the release workflow](../.github/workflows/release.yml) on the candidate commit for an unpublished test archive. Check the contents on all three hosts. Install from the tarball in a clean project, import a SOFA file and bake and load an encoded bank. Check the player with its matching media file.
5. Once the candidate is approved, the maintainer creates an annotated tag matching the package version and pushes only that release ref. The tag job checks the version, builds all three pairs, verifies the unpacked package and publishes `com.kwanjoong.klang-0.2.0.tgz` and `SHA256SUMS` on GitHub Releases.

## Artifact contents

| Host | Under `Runtime/Plugins/` | Under `Editor/Tools~/` |
|---|---|---|
| macOS arm64 and x86_64 | `macOS/libaudioplugin_klang.dylib` | `macOS/klang-bake` |
| Linux x64 | `Linux/libaudioplugin_klang.so` | `Linux/klang-bake` |
| Windows x64 | `Windows/audioplugin_klang.dll` | `Windows/klang-bake.exe` |

CI transfers each pair in a tar archive to preserve executable bits. The final package includes `LICENSE.md`, `Third-Party Notices.txt` and their Unity metadata. In an assembled checkout, `KLANG_DESKTOP=all bash scripts/check-all.sh --package` requires all three pairs. The Git subtree contains only the macOS pair.

## OpenUPM registration

Check for an existing registration before submitting [the package](https://openupm.com/packages/add/). Select GitHub Release tracking so the registry consumes the assembled desktop tarball. Use the registration form’s timestamp and the repository, owner and MIT metadata from [package.json](../Packages/com.kwanjoong.klang/package.json). Set these tracking fields in the registration.

```yaml
trackingMode: githubRelease
githubReleaseAssetName: 'com.kwanjoong.klang-'
gitTagPrefix: 'v'
minVersion: '0.2.0'
readme: 'main:README.md'
```

After publication, check the registry version, compare its unpacked binaries and notices with the GitHub archive, then install from the registry in a clean project. Advertise registry installation only after that check succeeds.
