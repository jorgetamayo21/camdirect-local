# Releases

Policy: SemVer versioning with stable `vX.Y.Z` tags. `main` is the development
branch and is not published as a rolling package.


## Published

- `v0.1.2` (2026-12-16): elastic latency for network gaps (`GapPolicy`):
  the silence of a gap becomes delay (capped at 800 ms) and is recovered at
  2.5 %, without dropping audio or speeding up to 1.25×; video follows audio.
  Same assets as `v0.1.1` with the new version.
- `v0.1.1` (2026-12-15): first release of the public repository.
  - Assets: `CamDirectLocal-0.1.1-x86_64.AppImage`, its `.sha256` and
    `camdirect-local-0.1.1.tar.gz` (source for the PKGBUILD).
  - Audio: smoothed playout clock (`PlayoutClock`) with a startup warmup,
    audio event logging, immediate reconnection with the cause in the log and
    dropping of invalid RTP packets without closing the connection.
- `v0.1.0` (2026-12-14): the tag exists, but its release was published in the
  former private repository, before the history was rewritten. This
  repository has no `v0.1.0` release.

## Versioning

- `v0.1.x`: compatible fixes.
- `v0.2.0`: features or configuration/protocol changes.
- Optional: `vX.Y.Z-rc.N` before stable.
- One tag = one GitHub Release with every available artifact.

## Before tagging

1. Update `pkgver` in `packaging/arch/PKGBUILD` and, where relevant,
   `Cargo.toml` and the docs.
2. Pass `./scripts/check.sh`.
3. Test the real app: video, audio, PTZ and reconnection.
4. Commit every change.

## Tag and release

Create an annotated tag and push it:

```bash
git tag -a vX.Y.Z -m "CamDirect Local X.Y.Z"
git push origin vX.Y.Z
```

With a clean tree and `HEAD` on the tag, run:

```bash
./scripts/release.sh
```

The script:

- checks `HEAD == tag`;
- runs `./scripts/check.sh`;
- builds the AppImage from that tag and produces `.sha256`;
- creates `camdirect-local-<version>.tar.gz` with `git archive` from the tag;
- creates/updates the GitHub Release with the AppImage, checksum and tarball;
- updates the stable PKGBUILD `sha256sums`.

Then commit the PKGBUILD checksum:

```bash
git add packaging/arch/PKGBUILD
git commit -m "build(arch): pin X.Y.Z release checksums"
git push origin main
```

## Arch Linux

`packaging/arch/PKGBUILD` installs `camdirect-local` from the release tarball.
Verify with:

```bash
cd packaging/arch
updpkgsums
makepkg --cleanbuild --force
namcap PKGBUILD
```

No `-git` package is maintained; stable releases are the only official path.

## Future Windows / Android

When they exist, their artifacts are attached to the same `vX.Y.Z` tag
(Windows installer, Android APK/AAB) and documented in the release notes. If a
platform lags behind, the release ships the assets that are available.
