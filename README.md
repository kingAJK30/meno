# Meno

**A study tool for your terminal or browser. Give it your notes and a local language model writes the questions; Meno then quizzes you, schedules your reviews, and writes more from the ones you miss.**

[![CI](https://github.com/kingAJK30/meno/actions/workflows/ci.yml/badge.svg)](https://github.com/kingAJK30/meno/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](#install)
[![Nix flake](https://img.shields.io/badge/nix-flake-5277C3.svg)](#install)

You upload your notes (Markdown, text, PDF, Word, HTML, EPUB, or images of a page) and a local language model writes the questions from them. Meno turns those into spaced-repetition flashcards, or an **endless session** that mixes your questions with new ones, aimed at what you keep getting wrong. When you stop, you are scored on how much you *improved*.

It runs in your terminal (or in a browser with `meno web`) and on your machine. Decks and history live in a local SQLite file, and the only network traffic is to the model server you choose. With no model at all, flashcards still work.

```text
┌ Endless: Cell biology · 0 answered  0 correct  · best streak 0 ──────────────────────────────────┐
│What organelle produces most of the cell's ATP?                                                   │
│✗ Incorrect                                                                                       │
│You answered: ribosome                                                                            │
│Expected:     Mitochondria  /  mitochondrion                                                      │
│Why: Ribosomes build proteins; ATP is made in the mitochondrion.                            │
│Source: cells.md                                                                                  │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
Enter next · e edit · d delete · ? more · Esc end   (a correct answer moves on by itself)
```

## Features

- **Decks from your notes.** Add notes to a new deck and the model writes the first questions from them. Notes stay on your machine and keep feeding later generation, so new questions keep coming from your material, not from the model's memory.
- **Two ways to study, one memory.** Endless sessions and flashcards share one [FSRS](https://github.com/open-spaced-repetition/rs-fsrs) schedule.
- **Endless mode.** Missed questions keep returning until you get them right, and new ones are generated in the background.
- **Quality-checked generation.** Every generated question is verified by a second model pass and checked against duplicates before it joins your deck.
- **Forgiving grading.** Typos are tolerated, close answers get a model verdict (vague or partial answers do not pass), and you can always overrule the mark.
- **Terminal or browser.** `meno` is the terminal app; `meno web` serves the same library and sessions on a local port, or self-hosted behind a token. See [Web mode](docs/usage.md#web-mode).
- **Short-answer, cloze and multiple-choice** questions, with TeX math (`$\frac{1}{2}$` shows as ½ in the terminal and is typeset with KaTeX in the browser).
- **Runs on a small local model.** The default, `qwen3.5:4b`, needs about 3 GB, so it works on a typical laptop without a graphics card; no cloud account or API key.
- **Private and offline-capable.** No account, no telemetry. A deck, with its notes and your progress, is one `.meno` file you can back up or share; older text and CSV decks still import, and decks export to Anki.

## Install

Pick the line for your system. Each gives you one program, `meno`: it opens in the terminal, and `meno web` is the same in your browser.

| System | Command |
|---|---|
| **macOS, Linux** | `brew install kingAJK30/meno/meno` |
| **Windows** | `scoop bucket add meno https://github.com/kingAJK30/scoop-meno` then `scoop install meno` |
| **Nix** | `nix run github:kingAJK30/meno` (or `#web`) |
| **Docker** (browser version) | `docker run -p 7878:7878 -v meno-data:/data -e MENO_WEB_TOKEN=pick-a-long-token ghcr.io/kingajk30/meno` |

**No Homebrew or Scoop?** One script does the same, and you can read it first ([`install.sh`](install.sh), [`install.ps1`](install.ps1)):

```sh
# macOS, Linux
curl -fsSL https://raw.githubusercontent.com/kingAJK30/meno/main/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/kingAJK30/meno/main/install.ps1 | iex
```

The scripts download the build for your machine from the [latest release](https://github.com/kingAJK30/meno/releases/latest), check its SHA-256 checksum, and install into your own folder (`~/.local/bin`, or `%LOCALAPPDATA%\Programs\meno` on Windows). They never ask for administrator rights. Until the first stable release, add `--pre` (`sh -s -- --pre`) or set `MENO_PRE=1` to install the newest release candidate. To remove Meno, run `meno uninstall` (your decks and settings are kept; add `--purge` to delete them too). `meno paths` shows where they live.

Prebuilt downloads (macOS Apple Silicon and Intel, Linux x86_64 and arm64, Windows x86_64) are on the [releases page](https://github.com/kingAJK30/meno/releases), each with its checksum.

**From source** (Rust 1.89+; SQLite is bundled):

```sh
git clone https://github.com/kingAJK30/meno.git
cd meno
cargo build --release
./target/release/meno
```

**What else you need.** To write questions from your notes, an AI model: the easiest is [Ollama](https://ollama.com) (`ollama pull qwen3.5:4b`). It is a small model (about 3 GB) that runs on most laptops, with or without a graphics card; `qwen3:8b` is a little better at rewording unclear questions if you have the memory. To read scanned PDFs and photos, [Tesseract](https://github.com/tesseract-ocr/tesseract) (`brew install tesseract`, `sudo apt install tesseract-ocr`, or `winget install UB-Mannheim.TesseractOCR`). Without either you can still import a deck file and study it with flashcards.

Needs a Unicode terminal; on Windows use Windows Terminal. Linux, macOS and Windows 10/11 are supported. Home Manager and NixOS modules are described in [docs/configuration.md](docs/configuration.md#nix-modules).

## Quick start

```sh
meno new "Cell biology" examples/notes/cells.md   # the model writes questions from your notes
meno                                                  # open the app
```

In the library, `Enter` starts studying a deck. `o` opens it instead, and from there:

| Key | What it does |
|---|---|
| `n` | **Study** (endless). No length, no stops: your questions mixed with generated ones. `Esc` ends it and shows your improvement score. |
| `f` | **Flashcards.** Due cards first, then new ones. Reveal with `Space`, rate recall `1`–`4`. |
| `m` | **Question style.** How hard new questions are, and which kinds, for this deck. |
| `a` | **Add notes.** |

`?` lists every key, `N` makes another deck (from notes, or from a deck file), and `s` connects a model. `meno new` needs a model; without one, import a ready-made deck instead (`meno import examples/biology.txt`).

## Making a deck

The main way is from your notes: `N` in the library (or `meno new NAME FILES…`, or the form in `meno web`) takes a name and your note files, and the local model writes the first batch of questions from them. Add notes to a deck at any time with `a`; every later round of generation draws on them. Scanned PDFs and photos of pages are read with [Tesseract](https://github.com/tesseract-ocr/tesseract) in seconds (included in the Nix package and Docker image; elsewhere install it and set `ocr.languages`); a vision model is only for pages OCR cannot read (see [configuration](docs/configuration.md#ocr)). Details are in [Using Meno](docs/usage.md#making-a-deck-from-your-notes).

### Writing questions by hand

You can also write questions yourself. A deck file is text: `Q:` starts a question, `C:` starts a cloze, and any other line continues the one above it. Import it with `i` or `meno import`.

```text
# Deck: Cell biology
Tags: biology

Q: What organelle produces most of the cell's ATP?
A: Mitochondria
Alt: mitochondrion
Why: Oxidative phosphorylation happens on the inner membrane.

C: The {{nucleus}} stores the cell's DNA.

Q: Which of these is a prokaryote?
- [ ] Yeast
- [x] E. coli
- [ ] Amoeba
```

More examples are in [`examples/`](examples), including a sample notes file. The `.meno` archive, CSV, TeX math and export are covered in [docs/decks.md](docs/decks.md).

## Connecting a model (optional)

Meno generates questions and judges close answers with any OpenAI-compatible server. With [Ollama](https://ollama.com):

```sh
ollama pull qwen3.5:4b
```

The defaults already point at `http://localhost:11434/v1` with `qwen3.5:4b`. It is small enough for most machines and also reads images, so `llm.vision_model = "qwen3.5:4b"` lets one model do both; for a bit more quality when you have the memory, use `qwen3:8b` (`ollama pull qwen3:8b`). Press `s` in Meno to change them and `t` to test the connection. See [docs/configuration.md](docs/configuration.md) for API keys and every setting.

## Documentation

| | |
|---|---|
| [Using Meno](docs/usage.md) | Study modes, all key bindings, grading, command line |
| [Decks](docs/decks.md) | Notes, the `.meno` archive, the text format, CSV/TSV, math, export |
| [Configuration](docs/configuration.md) | Model setup, settings, Nix modules |
| [Architecture](docs/architecture.md) | How it works, design decisions, known limits |

## Contributing

Issues and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
