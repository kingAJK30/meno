#!/usr/bin/env bash
# Test the install scripts and the package templates against a pretend GitHub.
#
#   packaging/test.sh
#
# Needs python3 and a POSIX shell; also runs install.ps1 if `pwsh` is installed.
# Nothing is downloaded from the internet and nothing outside a temp folder is
# touched. Exits non-zero if any check fails.
set -u

here="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
port="${PORT:-$((20000 + RANDOM % 20000))}"
server_pid=""
cleanup() { [ -n "$server_pid" ] && kill "$server_pid" 2>/dev/null; rm -rf "$work"; }
trap cleanup EXIT

pass=0; failed=0
ok()   { pass=$((pass + 1)); printf '  ok   %s\n' "$1"; }
bad()  { failed=$((failed + 1)); printf '  FAIL %s\n' "$1"; }
check() { # description, then a command that must succeed
  desc="$1"; shift
  if "$@" >/dev/null 2>&1; then ok "$desc"; else bad "$desc"; fi
}
refuses() { # description, then a command that must fail
  desc="$1"; shift
  if "$@" >/dev/null 2>&1; then bad "$desc"; else ok "$desc"; fi
}

# --- a pretend release site ---------------------------------------------------

mkrelease() { # tag, then the targets it has builds for
  tag="$1"; shift
  mkdir -p "$work/site/download/$tag"
  for target in "$@"; do
    name="meno-$tag-$target"
    mkdir -p "$work/stage/$name"
    case "$target" in
      *windows*) exe=".exe" ;;
      *) exe="" ;;
    esac
    printf '#!/bin/sh\necho "meno %s"\n' "${tag#v}" > "$work/stage/$name/meno$exe"
    printf '#!/bin/sh\necho web\n' > "$work/stage/$name/meno-web$exe"
    chmod +x "$work/stage/$name/meno$exe" "$work/stage/$name/meno-web$exe"
    case "$target" in
      *windows*)
        python3 - "$work/stage" "$name" "$work/site/download/$tag/$name.zip" <<'PY'
import sys, os, zipfile
stage, name, out = sys.argv[1:4]
with zipfile.ZipFile(out, "w") as z:
    for exe in ("meno.exe", "meno-web.exe"):
        info = zipfile.ZipInfo(f"{name}/{exe}")
        info.external_attr = 0o755 << 16
        z.writestr(info, open(os.path.join(stage, name, exe)).read())
PY
        archive="$name.zip" ;;
      *)
        (cd "$work/stage" && tar czf "$work/site/download/$tag/$name.tar.gz" "$name")
        archive="$name.tar.gz" ;;
    esac
    if command -v sha256sum >/dev/null 2>&1; then
      (cd "$work/site/download/$tag" && sha256sum "$archive" >> SHA256SUMS)
    else
      (cd "$work/site/download/$tag" && shasum -a 256 "$archive" >> SHA256SUMS)
    fi
  done
}

linux=x86_64-unknown-linux-gnu
mkrelease v1.0.0 "$linux" aarch64-apple-darwin x86_64-pc-windows-msvc
mkrelease v1.1.0-rc.1 "$linux" x86_64-pc-windows-msvc
# A release whose download was corrupted after its checksum was written.
mkrelease v0.9.0 "$linux" x86_64-pc-windows-msvc
echo corrupted >> "$work/site/download/v0.9.0/meno-v0.9.0-$linux.tar.gz"
echo corrupted >> "$work/site/download/v0.9.0/meno-v0.9.0-x86_64-pc-windows-msvc.zip"
cat > "$work/site/releases.json" <<'JSON'
[{"tag_name": "v1.1.0-rc.1", "prerelease": true},
 {"tag_name": "v1.0.0", "prerelease": false},
 {"tag_name": "v0.9.0", "prerelease": false}]
JSON

python3 "$here/packaging/fake_github.py" "$port" "$work/site" &
server_pid=$!
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
  curl -fs "http://127.0.0.1:$port/releases/latest" -o /dev/null && break
  sleep 0.25
done

base="http://127.0.0.1:$port"
export MENO_DOWNLOAD_BASE="$base/download" MENO_LATEST_URL="$base/releases/latest" MENO_API_URL="$base/api/releases"
export MENO_TARGET="$linux" MENO_SKIP_PATH=1

# --- install.sh -----------------------------------------------------------------

echo "install.sh"
sh_run() { sh "$here/install.sh" "$@"; }

d="$work/sh1"
check "installs the newest stable release by default" sh_run --dir "$d"
check "  and the programs run" test "$("$d/meno" --version)" = "meno 1.0.0"
check "  both of them are there" test -x "$d/meno-web"
d="$work/sh2"
sh_run --pre --dir "$d" >/dev/null 2>&1
check "--pre installs the newest release of any kind" test "$("$d/meno" --version 2>/dev/null)" = "meno 1.1.0-rc.1"
d="$work/sh3"
MENO_VERSION=1.0.0 sh_run --dir "$d" >/dev/null 2>&1
check "a version given without the v is accepted" test "$("$d/meno" --version 2>/dev/null)" = "meno 1.0.0"
d="$work/sh4"
refuses "a download that fails its checksum is refused" sh_run --version v0.9.0 --dir "$d"
check "  and nothing is installed" test ! -e "$d/meno"
refuses "a release with no build for this machine is refused" env MENO_TARGET=aarch64-unknown-linux-gnu sh "$here/install.sh" --version v1.0.0 --dir "$work/sh5"
refuses "a release that does not exist is refused" sh_run --version v7.7.7 --dir "$work/sh6"
refuses "an unknown option is refused" sh_run --nope
check "--help works" sh_run --help
check "an old install is replaced, not left half-written" sh -c "
  sh '$here/install.sh' --dir '$work/sh7' >/dev/null 2>&1 && sh '$here/install.sh' --pre --dir '$work/sh7' >/dev/null 2>&1 \
  && test \"\$('$work/sh7/meno' --version)\" = 'meno 1.1.0-rc.1' && test ! -e '$work/sh7/meno.new'"
check "it can be piped into sh, as people will run it" sh -c "cat '$here/install.sh' | sh -s -- --dir '$work/sh8' && test -x '$work/sh8/meno'"

# --- install.ps1 (only where PowerShell exists) -----------------------------------

echo "install.ps1"
if command -v pwsh >/dev/null 2>&1; then
  # Run the script the way people do: its text piped into iex. Variables given as
  # arguments (NAME=value) are set for that run only.
  ps_run() {
    env "$@" pwsh -NoProfile -Command "try { Get-Content '$here/install.ps1' -Raw | iex } catch { exit 3 }"
  }
  d="$work/ps1"
  check "installs the newest stable release, piped into iex" ps_run MENO_INSTALL_DIR="$d"
  check "  and both programs are there" test -f "$d/meno.exe" -a -f "$d/meno-web.exe"
  d="$work/ps2"
  refuses "a download that fails its checksum is refused" ps_run MENO_VERSION=v0.9.0 MENO_INSTALL_DIR="$d"
  check "  and nothing is installed" test ! -e "$d/meno.exe"
  d="$work/ps3"
  ps_run MENO_PRE=1 MENO_INSTALL_DIR="$d" >/dev/null 2>&1
  check "MENO_PRE installs the newest release of any kind" test -f "$d/meno.exe"
  refuses "a release that does not exist is refused" ps_run MENO_VERSION=v7.7.7 MENO_INSTALL_DIR="$work/ps4"
  check "the script parses" pwsh -NoProfile -Command "\$e=\$null; [void][System.Management.Automation.Language.Parser]::ParseFile('$here/install.ps1',[ref]\$null,[ref]\$e); if (\$e) { exit 1 }"
else
  echo "  (skipped: pwsh is not installed)"
fi

# --- the package templates -----------------------------------------------------------

echo "packaging/render.sh"
mkdir -p "$work/sums"
for t in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  ext=tar.gz; case "$t" in *windows*) ext=zip ;; esac
  h="$(printf 'build %s' "$t" | (sha256sum 2>/dev/null || shasum -a 256) | cut -d' ' -f1)"
  echo "$h  meno-v2.0.0-$t.$ext" > "$work/sums/meno-v2.0.0-$t.$ext.sha256"
done
check "fills in every placeholder" sh "$here/packaging/render.sh" 2.0.0 "$work/sums" "$work/out"
check "  the formula names the release" grep -q 'version "2.0.0"' "$work/out/meno.rb"
check "  with the right hash for each platform" grep -q "$(cut -d' ' -f1 "$work/sums/meno-v2.0.0-aarch64-apple-darwin.tar.gz.sha256")" "$work/out/meno.rb"
check "  and nothing is left unfilled" test -z "$(grep -h '@[A-Z_]*@' "$work/out/meno.rb" "$work/out/meno.json")"
if command -v python3 >/dev/null 2>&1; then
  check "  the Scoop manifest is valid JSON" python3 -c "import json,sys; d=json.load(open('$work/out/meno.json')); assert d['version']=='2.0.0' and len(d['architecture']['64bit']['hash'])==64"
fi
rm "$work/sums/meno-v2.0.0-x86_64-pc-windows-msvc.zip.sha256"
refuses "a missing checksum stops it, so nothing half-filled is published" sh "$here/packaging/render.sh" 2.0.0 "$work/sums" "$work/out2"

echo
echo "$pass passed, $failed failed"
[ "$failed" -eq 0 ]
