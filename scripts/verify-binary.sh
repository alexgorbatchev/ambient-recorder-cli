#!/usr/bin/env bash
# Verify a macOS executable's architecture, deployment target, signature, linked
# libraries, privacy metadata and offline output.
set -euo pipefail
cd "$(dirname "$0")/.."
binary="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
expected_version="$2"
evidence="$(mktemp -d)"
trap 'rm -rf -- "$evidence"' EXIT
test -x "$binary"
test "$(lipo -archs "$binary")" = "$(uname -m)"
otool -l "$binary" | awk '$1 == "minos" { found=1; if ($2 != "14.2") { bad=1; print "Unexpected minimum macOS: " $2 > "/dev/stderr" } } END { exit (bad || !found) }'
codesign --verify --strict --verbose "$binary"
for mode in 0 1; do
  test "$(AGENT=$mode "$binary" --version)" = "$expected_version"
  (cd "$evidence" && AGENT=$mode "$binary" skill) > "$evidence/skill-$mode"
done
cmp "$evidence/skill-0" "$evidence/skill-1"
grep -qx '  npx skills add alexgorbatchev/ambient-recorder-cli --skill ambient-recorder' "$evidence/skill-0"
AGENT=1 "$binary" recording start --help > "$evidence/agent-help"
IFS= read -r first_line < "$evidence/agent-help"
# shellcheck disable=SC2016
test "$first_line" = 'ALERT: Agents must read `AGENT=1 ambient-recorder skill` before using this tool.'
otool -L "$binary" | awk 'NR > 1 && $1 !~ /^\/System\/Library\/Frameworks\// && $1 !~ /^\/usr\/lib\// { bad=1; print "Unexpected dynamic dependency: " $1 > "/dev/stderr" } END { exit bad }'
otool -P "$binary" | sed -n '/^<?xml/,$p' > "$evidence/Info.plist"
plutil -lint "$evidence/Info.plist"
test "$(plutil -extract CFBundleIdentifier raw "$evidence/Info.plist")" = com.alexgorbatchev.ambient-recorder
test -n "$(plutil -extract NSMicrophoneUsageDescription raw -expect string "$evidence/Info.plist")"
test -n "$(plutil -extract NSAudioCaptureUsageDescription raw -expect string "$evidence/Info.plist")"
printf 'Verified %s version %s (%s)\n' "$binary" "$expected_version" "$(uname -m)"
