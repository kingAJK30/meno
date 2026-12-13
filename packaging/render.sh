#!/bin/sh
# Fill in the Homebrew formula and the Scoop manifest for a release.
#
#   packaging/render.sh VERSION CHECKSUM_DIR OUT_DIR
#
# VERSION has no leading "v" (0.9.0). CHECKSUM_DIR holds the meno-v<VERSION>-<target>.*.sha256
# files the release build wrote ("<hash>  <file>"). The result is OUT_DIR/meno.rb and
# OUT_DIR/meno.json. Fails if a checksum is missing, so a package is never published
# with a blank or stale hash.
set -eu

[ $# -eq 3 ] || { echo "usage: $0 VERSION CHECKSUM_DIR OUT_DIR" >&2; exit 2; }
version="$1"; sums="$2"; out="$3"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"

targets="aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu x86_64-pc-windows-msvc"

# The sed program that fills the placeholders, built up target by target.
program="s|@VERSION@|$version|g"
for target in $targets; do
  case "$target" in *windows*) ext=zip ;; *) ext=tar.gz ;; esac
  file="$sums/meno-v$version-$target.$ext.sha256"
  [ -f "$file" ] || { echo "missing checksum file: $file" >&2; exit 1; }
  hash="$(awk '{ print $1; exit }' "$file")"
  case "$hash" in
    *[!0-9a-fA-F]*|"") echo "bad checksum in $file" >&2; exit 1 ;;
  esac
  [ "${#hash}" -eq 64 ] || { echo "checksum in $file is not 64 hex digits" >&2; exit 1; }
  placeholder="$(printf '%s' "$target" | tr 'a-z-' 'A-Z_')"
  program="$program;s|@SHA_${placeholder}@|$(printf '%s' "$hash" | tr 'A-F' 'a-f')|g"
done

sed "$program" "$here/homebrew/meno.rb.tmpl" > "$out/meno.rb"
sed "$program" "$here/scoop/meno.json.tmpl" > "$out/meno.json"

# Nothing may be left unfilled.
if grep -n '@[A-Z_]*@' "$out/meno.rb" "$out/meno.json"; then
  echo "placeholders were left unfilled" >&2; exit 1
fi
echo "wrote $out/meno.rb and $out/meno.json for $version"
