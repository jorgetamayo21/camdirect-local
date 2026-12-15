#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${1:-$(sed -n 's/^pkgver=//p' packaging/arch/PKGBUILD)}"
TAG="v$VERSION"
APPIMAGE="packaging/linux/dist/CamDirectLocal-$VERSION-x86_64.AppImage"
TARBALL_NAME="camdirect-local-$VERSION.tar.gz"

if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Versión inválida: $VERSION" >&2
  exit 1
fi
if ! git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  echo "Falta tag $TAG. Crear y pushear tag anotado antes." >&2
  exit 1
fi
if [[ "$(git rev-parse HEAD)" != "$(git rev-parse "$TAG^{commit}")" ]]; then
  echo "HEAD no coincide con $TAG. Hacer checkout del tag." >&2
  exit 1
fi
if [[ -n "$(git status --porcelain)" ]]; then
  echo "Árbol de trabajo sucio. Commitear antes del release." >&2
  exit 1
fi

./scripts/check.sh

if [[ ! -f packaging/ffmpeg/out/lib/libavcodec.so ]]; then
  ./packaging/ffmpeg/build-lgpl.sh
fi
VERSION="$VERSION" ./packaging/linux/build-appimage.sh

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
TARBALL="$TMP/$TARBALL_NAME"
git archive --format=tar.gz --prefix="camdirect-local-$VERSION/" -o "$TARBALL" "$TAG"

TARBALL_SHA="$(sha256sum "$TARBALL" | awk '{print $1}')"
python3 - "$TARBALL_SHA" <<'PY'
from pathlib import Path
import re
import sys
path = Path("packaging/arch/PKGBUILD")
text = path.read_text()
text = re.sub(
    r"^sha256sums=\(.*\)$",
    f"sha256sums=('{sys.argv[1]}')",
    text,
    count=1,
    flags=re.M,
)
path.write_text(text)
PY

if gh release view "$TAG" >/dev/null 2>&1; then
  gh release upload "$TAG" "$TARBALL" "$APPIMAGE" "$APPIMAGE.sha256" --clobber
else
  gh release create "$TAG" "$TARBALL" "$APPIMAGE" "$APPIMAGE.sha256" \
    --title "CamDirect Local $VERSION" --generate-notes
fi

echo "Release $TAG publicado."
echo "Commitear checksum: git add packaging/arch/PKGBUILD && git commit -m \"build(arch): pin $VERSION release checksums\""
