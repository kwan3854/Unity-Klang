# OpenUPM & Semantic Versioning Release Guide

Unity-Klang uses strict **Semantic Versioning (`vMAJOR.MINOR.PATCH`)** so OpenUPM and Unity Package Manager users can pin and upgrade releases safely.

## 1. Release Flow (Automated)

1. Ensure `Packages/com.kwanjoong.klang/package.json` `"version"` matches the target SemVer (e.g. `"0.1.0"`, `"0.2.0"` — never leave `-preview` on a stable release).
2. Update `CHANGELOG.md` under `## [X.Y.Z] - YYYY-MM-DD`.
3. Commit on `main` and create an annotated tag matching `package.json`:
   ```bash
   git tag -a v0.1.0 -m "Release v0.1.0"
   git push origin main --tags
   ```
4. `.github/workflows/release.yml` automatically:
   - Runs full native CI builds across macOS (universal arm64+x64), Linux x64, and Windows x64.
   - Verifies that `GITHUB_REF_NAME == v$version`.
   - Stages all native libraries, validates the package via `scripts/check-all.sh --package`, bundles `com.kwanjoong.klang-X.Y.Z.tgz`, and publishes the GitHub Release.
5. OpenUPM's automated pipeline detects the new `vX.Y.Z` Git tag within minutes and publishes `com.kwanjoong.klang@X.Y.Z` to `https://package.openupm.com`.

## 2. One-Time OpenUPM Registration

Once `v0.1.0` is tagged and pushed to GitHub, register the package on OpenUPM (`https://openupm.com/packages/add/` or PR to `openupm/openupm` adding `data/packages/com.kwanjoong.klang.yml`):

```yaml
name: com.kwanjoong.klang
displayName: Klang Audio
description: >-
  Full-stack open-source native audio middleware for Unity (Unity 6+ & Unity 7
  CoreCLR ready): Rust SIMD DSP, in-editor DAW, raytraced 3D acoustics,
  interactive music, mixer & physical Foley.
repoUrl: 'https://github.com/kwan3854/Unity-Klang'
parentRepoUrl: null
licenseSpdxId: MIT
licenseName: MIT License
topics:
  - audio
  - utilities
hunter: kwan3854
gitTagPrefix: 'v'
gitTagIgnore: ''
minVersion: '0.1.0'
image: 'https://raw.githubusercontent.com/kwan3854/Unity-Klang/main/docs/images/klang-banner.svg'
readme: 'main:README.md'
readme_zhCN: ''
displayName_zhCN: ''
description_zhCN: ''
createdAt: 1735257600000
```
