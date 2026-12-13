#!/usr/bin/env bash
set -euo pipefail
VERSION="${1:?usage: $0 <version>}"

# Portable across GNU and BSD/macOS. Updates [workspace.package] version and
# workspace internal path dependencies (bolivar-core, bolivar-icu, bolivar-typst).
python3 - "$VERSION" <<'PY'
import pathlib, re, sys

version = sys.argv[1]
path = pathlib.Path("Cargo.toml")
text = path.read_text(encoding="utf-8")

text, n0 = re.subn(r'(?m)^version = "[^"]*"$', f'version = "{version}"', text, count=1)
assert n0 == 1, "failed to update workspace version in Cargo.toml"

for crate, subdir in [
    ("bolivar-core", "crates/core"),
    ("bolivar-icu", "crates/icu"),
    ("bolivar-typst", "crates/typst"),
]:
    pattern = rf'({re.escape(crate)} = \{{ path = "{re.escape(subdir)}", version = )"[^"]*"'
    text, n = re.subn(pattern, rf'\g<1>"{version}"', text, count=1)
    assert n == 1, f"failed to update {crate} version in Cargo.toml"

path.write_text(text, encoding="utf-8")
PY

# Regenerate Cargo.lock. Not `cargo check`: that runs build scripts, which
# made this job compile ICU from source on every release.
cargo update --workspace --quiet
