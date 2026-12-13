#!/bin/sh
# Install Meno on Linux or macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/kingAJK30/meno/main/install.sh | sh
#
# It downloads the build for this machine from the GitHub release, checks its
# SHA-256 checksum, and puts `meno` (the terminal app) and `meno-web` (the
# browser version) in ~/.local/bin. Nothing else on the machine is touched, and
# it never asks for sudo.
#
# Options (or the environment variable in brackets):
#   --version vX.Y.Z   install that release                       [MENO_VERSION]
#   --pre              the newest release even if it is a pre-release
#   --dir DIR          where to put the programs (default ~/.local/bin) [MENO_INSTALL_DIR]
#   --help
#
# To remove Meno: delete the two programs, and (if you want your decks gone too)
# the folders printed by `meno paths`.

set -eu

REPO="kingAJK30/meno"
DOWNLOAD_BASE="${MENO_DOWNLOAD_BASE:-https://github.com/$REPO/releases/download}"
LATEST_URL="${MENO_LATEST_URL:-https://github.com/$REPO/releases/latest}"
API_URL="${MENO_API_URL:-https://api.github.com/repos/$REPO/releases}"

version="${MENO_VERSION:-}"
dir="${MENO_INSTALL_DIR:-$HOME/.local/bin}"
pre=0

say() { printf '%s\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<'HELP'
Install Meno on Linux or macOS.

  curl -fsSL https://raw.githubusercontent.com/kingAJK30/meno/main/install.sh | sh

Options (pass them after `sh -s --` when piping):
  --version vX.Y.Z   install that release                    (env MENO_VERSION)
  --pre              the newest release, even if it is a pre-release
  --dir DIR          where to put the programs, default ~/.local/bin (env MENO_INSTALL_DIR)
  --help             this text

It checks the download against the release's SHA-256 checksums and never asks
for sudo. To remove Meno, delete the two programs it installed; "meno paths"
shows where your decks and settings are kept.
HELP
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version) [ $# -ge 2 ] || fail "--version needs a value"; version="$2"; shift 2 ;;
    --pre) pre=1; shift ;;
    --dir) [ $# -ge 2 ] || fail "--dir needs a value"; dir="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown option: $1 (try --help)" ;;
  esac
done

# --- fetching ---------------------------------------------------------------

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL "$1" -o "$2"; }
  fetch_stdout() { curl -fsSL "$1"; }
  final_url() { curl -fsSL -o /dev/null -w '%{url_effective}' "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
  fetch_stdout() { wget -q -O - "$1"; }
  final_url() { wget -q --max-redirect=5 -S --spider "$1" 2>&1 | sed -n 's/^ *Location: *//p' | tail -n 1; }
else
  fail "I need curl or wget to download Meno, and found neither."
fi

# --- which build is this machine? -------------------------------------------

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Linux)
      case "$arch" in
        x86_64|amd64) cpu=x86_64 ;;
        aarch64|arm64) cpu=aarch64 ;;
        *) fail "there is no Linux build for $arch yet. Options: Docker, Nix, or building from source (see the README)." ;;
      esac
      # The Linux builds need glibc. Alpine and a few others use musl instead.
      if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
        fail "this system uses musl (Alpine?), which the prebuilt Linux build does not support. Use Docker, Nix, or build from source (see the README)."
      fi
      echo "$cpu-unknown-linux-gnu"
      ;;
    Darwin)
      # A shell running under Rosetta reports x86_64 on an Apple Silicon Mac;
      # ask the hardware, because the native build is the one to install.
      if [ "$arch" = "x86_64" ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = "1" ]; then
        arch=arm64
      fi
      case "$arch" in
        arm64|aarch64) echo "aarch64-apple-darwin" ;;
        x86_64) echo "x86_64-apple-darwin" ;;
        *) fail "there is no macOS build for $arch." ;;
      esac
      ;;
    MINGW*|MSYS*|CYGWIN*)
      fail "this looks like Windows. Run the PowerShell installer instead: irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex"
      ;;
    *) fail "there is no build for $os. Options: Docker, Nix, or building from source (see the README)." ;;
  esac
}

target="${MENO_TARGET:-$(detect_target)}"

# --- which release? ---------------------------------------------------------

latest_stable() {
  # The /releases/latest page redirects to /releases/tag/<tag> for the newest
  # release that is not a pre-release. No API, so no rate limit.
  url="$(final_url "$LATEST_URL" 2>/dev/null || true)"
  tag="${url##*/}"
  case "$tag" in
    v[0-9]*) echo "$tag" ;;
    *) echo "" ;;
  esac
}

latest_any() {
  # The newest release of any kind: the first one the API lists.
  # The first "tag_name" in the reply, whether the JSON is on one line or many.
  fetch_stdout "$API_URL?per_page=1" 2>/dev/null \
    | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 \
    | sed 's/.*"\([^"]*\)"$/\1/'
}

if [ -z "$version" ]; then
  if [ "$pre" = 1 ]; then
    version="$(latest_any)"
  else
    version="$(latest_stable)"
  fi
  if [ -z "$version" ]; then
    if [ "$pre" = 0 ]; then
      fail "I couldn't find a stable release yet. If Meno is still in its release-candidate stage, run again with --pre (or --version v0.9.0-rc.3)."
    fi
    fail "I couldn't find a release to install. Is $REPO reachable from here?"
  fi
fi
case "$version" in v*) ;; *) version="v$version" ;; esac

# --- download and check -----------------------------------------------------

archive="meno-$version-$target.tar.gz"
tmp="$(mktemp -d 2>/dev/null || mktemp -d -t meno)"
trap 'rm -rf "$tmp"' EXIT INT TERM

say "Installing Meno $version for $target"
fetch "$DOWNLOAD_BASE/$version/$archive" "$tmp/$archive" \
  || fail "couldn't download $DOWNLOAD_BASE/$version/$archive. Is there a release $version with a build for $target?"
fetch "$DOWNLOAD_BASE/$version/SHA256SUMS" "$tmp/SHA256SUMS" \
  || fail "couldn't download the checksums for $version, so I can't check the download."

expected="$(awk -v f="$archive" '$2 == f || $2 == "*" f { print $1; exit }' "$tmp/SHA256SUMS")"
[ -n "$expected" ] || fail "$archive is not listed in the release's checksums."
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$archive" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  actual="$(shasum -a 256 "$tmp/$archive" | awk '{ print $1 }')"
else
  fail "I need sha256sum or shasum to check the download, and found neither."
fi
[ "$actual" = "$expected" ] || fail "the download does not match its checksum (expected $expected, got $actual). Nothing was installed."

# --- install ------------------------------------------------------------------

tar -xzf "$tmp/$archive" -C "$tmp"
src="$tmp/meno-$version-$target"
[ -f "$src/meno" ] && [ -f "$src/meno-web" ] || fail "the download did not contain the programs I expected."

mkdir -p "$dir" || fail "couldn't create $dir (use --dir to choose another place)."
for program in meno meno-web; do
  cp "$src/$program" "$dir/$program.new"
  chmod 755 "$dir/$program.new"
  mv -f "$dir/$program.new" "$dir/$program"
done
# A file fetched by a browser carries a "from the internet" mark that macOS
# blocks; one fetched here does not, but clear it in case.
if [ "$(uname -s)" = "Darwin" ]; then
  xattr -d com.apple.quarantine "$dir/meno" "$dir/meno-web" 2>/dev/null || true
fi

say ""
say "Installed: $("$dir/meno" --version 2>/dev/null || echo meno) in $dir"

case ":$PATH:" in
  *":$dir:"*) ;;
  *)
    say ""
    say "$dir is not on your PATH yet. Add it with:"
    case "${SHELL:-}" in
      */zsh)  say "  echo 'export PATH=\"$dir:\$PATH\"' >> ~/.zshrc && source ~/.zshrc" ;;
      */fish) say "  fish_add_path $dir" ;;
      *)      say "  echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile && . ~/.profile" ;;
    esac
    ;;
esac

say ""
say "Next:"
say "  meno          open the app (press ? for the keys)"
say "  meno-web      the same in your browser"
say ""
say "To write questions from your notes Meno needs an AI model. The easiest is Ollama:"
say "  https://ollama.com   then:  ollama pull qwen3:8b"
say "Without one you can still import a deck file and study it with flashcards."
say "To read scanned PDFs and photos it also needs Tesseract:"
if [ "$(uname -s)" = "Darwin" ]; then
  say "  brew install tesseract"
else
  say "  sudo apt install tesseract-ocr     (or your system's equivalent)"
fi
