# Meno

**A study tool for your terminal or browser that quizzes you, schedules your reviews, and writes new questions from the ones you miss.**

[![CI](https://github.com/kingAJK30/meno/actions/workflows/ci.yml/badge.svg)](https://github.com/kingAJK30/meno/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#install)
[![Nix flake](https://img.shields.io/badge/nix-flake-5277C3.svg)](#install)

You write questions in a plain-text file. Meno turns them into tests, spaced-repetition flashcards, or an **endless session** that mixes your questions with new ones written by a local language model, aimed at what you keep getting wrong. When you stop, you are scored on how much you *improved*.

It runs in your terminal (or in a browser with `meno-web`) and on your machine. Decks and history live in a local SQLite file, and the only network traffic is to the model server you choose. With no model at all, tests and flashcards still work.

```text
┌ Endless: Cell biology · 0 answered  0 correct  · best streak 0 ──────────────────────────────────┐
│What organelle produces most of the cell's ATP?                                                   │
│✗ Incorrect                                                                                       │
│You answered: ribosome                                                                            │
│Expected:     Mitochondria  /  mitochondrion                                                      │
│Why: Oxidative phosphorylation happens on the inner membrane.                                     │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
Enter next · y/n override · x flag · Esc end session (a correct answer moves on by itself)
```

## Features

- **Three ways to study, one memory.** Tests, flashcards and endless sessions share one [FSRS](https://github.com/open-spaced-repetition/rs-fsrs) schedule.
- **Endless mode.** Missed questions keep returning until you get them right, and new ones are generated in the background.
- **Quality-checked generation.** Every generated question is verified by a second model pass and checked against duplicates before it joins your deck.
- **Forgiving grading.** Typos are tolerated, close answers get a model verdict, and you can always overrule the mark.
- **Terminal or browser.** `meno` is the terminal app; `meno-web` serves the same library and sessions on a local port, or self-hosted behind a token. See [Web mode](docs/usage.md#web-mode).
- **Short-answer, cloze and multiple-choice** questions, with TeX math (`$\frac{1}{2}$` shows as ½ in the terminal and is typeset with KaTeX in the browser).
- **Private and offline-capable.** No account, no telemetry. Import from CSV/TSV, export to Anki.

## Install

**With Nix** (flakes enabled):

```sh
nix run github:kingAJK30/meno              # try it
nix profile install github:kingAJK30/meno  # install it
nix run github:kingAJK30/meno#web          # the browser version
```

**With Cargo** (Rust 1.80+; SQLite is bundled):

```sh
git clone https://github.com/kingAJK30/meno.git
cd meno
cargo build --release
./target/release/meno
```

Needs a Unicode terminal. Linux is the primary platform and macOS should work; Windows is not supported yet. Home Manager and NixOS modules are described in [docs/configuration.md](docs/configuration.md#nix-modules).

## Quick start

```sh
meno import examples/biology.txt   # import a deck (.txt, .csv or .tsv)
meno                               # open the app
```

In the library, press `Enter` to open the deck, then:

| Key | Mode | What it does |
|---|---|---|
| `t` | **Test** | A scored, shuffled run (20 questions by default). Rate how sure you are; lucky guesses are scheduled sooner. |
| `f` | **Flashcards** | Due cards first, then new ones. Reveal with `Space`, rate recall `1`–`4`. |
| `n` | **Endless** | No length, no stops. Your questions mixed with generated ones; `Esc` ends it and shows your improvement score. |

Press `?` for in-app help, `i` to import another deck, and `s` to connect a model.

## Writing a deck

A deck is a text file. `Q:` starts a question, `C:` starts a cloze, and any other line continues the one above it.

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

More examples are in [`examples/`](examples). CSV, TeX math and export are covered in [docs/decks.md](docs/decks.md).

## Connecting a model (optional)

Meno generates questions and judges close answers with any OpenAI-compatible server. With [Ollama](https://ollama.com):

```sh
ollama pull qwen3:8b
```

The defaults already point at `http://localhost:11434/v1` with `qwen3:8b`. Press `s` in Meno to change them and `t` to test the connection. See [docs/configuration.md](docs/configuration.md) for API keys and every setting.

## Documentation

| | |
|---|---|
| [Using Meno](docs/usage.md) | Study modes, all key bindings, grading, command line |
| [Decks](docs/decks.md) | File format, CSV/TSV, math, export |
| [Configuration](docs/configuration.md) | Model setup, settings, Nix modules |
| [Architecture](docs/architecture.md) | How it works, design decisions, known limits |

## Contributing

Issues and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
