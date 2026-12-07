#!/usr/bin/env bash
set -euo pipefail

# Stage Typst's bundled fallback fonts ONCE into crates/ffi/jvm/fonts/ (plus manifest.txt)
# so the JVM JAR includes them once instead of duplicating them inside every platform native lib.
# manifest.txt lists each font as "<sha256>  <name>", so the JVM reuses a verified cached copy
# without reading the font out of the jar.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
OUT_DIR="${1:-$REPO_ROOT/crates/ffi/jvm/fonts}"
mkdir -p "$OUT_DIR"

ASSETS_SRC=$(cargo metadata --manifest-path "$REPO_ROOT/Cargo.toml" --format-version 1 --locked | python3 -c '
import json, pathlib, sys
meta = json.load(sys.stdin)
for pkg in meta["packages"]:
    if pkg["name"] == "typst-assets":
        print(pathlib.Path(pkg["manifest_path"]).parent / "files" / "fonts")
        sys.exit(0)
sys.exit("typst-assets package not found in cargo metadata")
')

FONTS=(
  LibertinusSerif-Regular.otf
  LibertinusSerif-Bold.otf
  LibertinusSerif-Italic.otf
  LibertinusSerif-BoldItalic.otf
  LibertinusSerif-Semibold.otf
  LibertinusSerif-SemiboldItalic.otf
  NewCMMath-Bold.otf
  NewCMMath-Book.otf
  NewCMMath-Regular.otf
  NewCM10-Regular.otf
  NewCM10-Bold.otf
  NewCM10-Italic.otf
  NewCM10-BoldItalic.otf
  DejaVuSansMono-Bold.ttf
  DejaVuSansMono-BoldOblique.ttf
  DejaVuSansMono-Oblique.ttf
  DejaVuSansMono.ttf
)

rm -f "$OUT_DIR"/*.otf "$OUT_DIR"/*.ttf "$OUT_DIR"/*.ttc "$OUT_DIR"/*.otc "$OUT_DIR/manifest.txt"
: > "$OUT_DIR/manifest.txt"
for f in "${FONTS[@]}"; do
  cp "$ASSETS_SRC/$f" "$OUT_DIR/$f"
  hash=$(shasum -a 256 "$OUT_DIR/$f" | cut -d ' ' -f 1)
  echo "$hash  $f" >> "$OUT_DIR/manifest.txt"
done

echo "Staged ${#FONTS[@]} Typst fonts into $OUT_DIR"
