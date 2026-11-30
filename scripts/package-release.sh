#!/usr/bin/env bash
# Verify bin/ambient-recorder and package it as dist/ambient-recorder_<version>_darwin_<arch>.tar.gz.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$1"
case "$(uname -m)" in
  arm64) arch=arm64 ;;
  x86_64) arch=amd64 ;;
  *) printf 'Unsupported release architecture\n' >&2; exit 1 ;;
esac
bash scripts/verify-binary.sh bin/ambient-recorder "$version"
mkdir -p .tmp dist
staging="$(mktemp -d "$PWD/.tmp/release.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
archive="$PWD/dist/ambient-recorder_${version}_darwin_${arch}.tar.gz"
files=(ambient-recorder LICENSE THIRD_PARTY_NOTICES.md README.md config.example.toml Cargo.lock SKILL.md licenses)
mkdir -p "$staging/archive/licenses/rust" "$staging/extracted"
cp bin/ambient-recorder LICENSE THIRD_PARTY_NOTICES.md README.md config.example.toml Cargo.lock skills/ambient-recorder/SKILL.md "$staging/archive/"
cp licenses/*.txt "$staging/archive/licenses/"
# Collect the license texts each linked Rust dependency ships with its sources.
cargo metadata --locked --format-version 1 --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" |
  jq -r '.packages[] | select(.source != null) | "\(.name)-\(.version)\t\(.manifest_path)"' |
  while IFS=$'\t' read -r name manifest; do
    find "$(dirname "$manifest")" -maxdepth 1 -type f \( -iname 'license*' -o -iname 'copying*' -o -iname 'notice*' \) -print0 |
      while IFS= read -r -d '' text; do
        mkdir -p "$staging/archive/licenses/rust/$name"
        cp "$text" "$staging/archive/licenses/rust/$name/"
      done
  done
COPYFILE_DISABLE=1 tar -czf "$archive" -C "$staging/archive" "${files[@]}"
tar -xzf "$archive" -C "$staging/extracted"
diff -r "$staging/archive" "$staging/extracted"
bash scripts/verify-binary.sh "$staging/extracted/ambient-recorder" "$version"
shasum -a 256 "$archive"
