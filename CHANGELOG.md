# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

### Added
- `meno-web`: the study modes in a browser, with a terminal-style look and keyboard shortcuts.
- TeX math is typeset in the browser with a bundled KaTeX.
- Docker image and NixOS module for `meno-web`.

### Changed
- The workspace is split into `meno-core`, `meno-tui` and `meno-web`; the study session lives in core.
