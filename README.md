# Meno

**A terminal study tool that quizzes you, schedules your reviews, and writes more questions from the ones you miss.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](#license)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#without-nix)
[![Nix flake](https://img.shields.io/badge/nix-flake-5277C3.svg)](#install)

Meno turns a plain-text file of questions into a study session you can keep going for as long as you like. Take a test, flip flashcards on a spaced-repetition schedule, or start an **endless session** where your own questions are mixed with fresh ones written, in the background, by a local language model, aimed at exactly what you have been getting wrong. Missed questions keep coming back until you get them right, and when you stop, you are scored on how much you *improved*.

Everything runs in your terminal and on your machine. Your decks and history live in a local SQLite file, and the only network traffic is to the model server you point it at (Ollama, llama.cpp, or any OpenAI-compatible endpoint). With no model at all, tests and flashcards still work fully.

## Contents

- [Features](#features)
- [A look at it](#a-look-at-it)
- [Install](#install)
- [Quick start](#quick-start)
- [Study modes](#study-modes)
- [Writing decks](#writing-decks)
- [Math](#math)
- [Connecting a model](#connecting-a-model)
- [Settings](#settings)
- [Command line](#command-line)
- [How it works](#how-it-works)
- [Known limits](#known-limits)
- [Development](#development)
- [Contributing](#contributing)
- [About the name](#about-the-name)
- [License](#license)
- [Acknowledgements](#acknowledgements)

## Features

- **Three ways to study, one memory.** Tests, flashcards and endless sessions all feed the same [FSRS](https://github.com/open-spaced-repetition/rs-fsrs) schedule, so a question you got wrong in a test comes back in your flashcards.
- **Endless mode.** Questions keep coming with no friction. Your deck's questions are interleaved with generated ones, missed questions return until fixed, and the final score measures improvement, not raw accuracy.
- **Retrieval practice first.** You answer before you see anything. Tests can ask how sure you were, and a lucky guess is scheduled sooner than a confident answer.
- **Generated questions with a quality gate.** Every candidate is checked by a second model pass (correctness, clarity, answerability) and against your existing questions, including paraphrases, before it joins your deck.
- **Forgiving, explainable grading.** Typos are tolerated, close answers go to the model for a verdict, and you can always overrule the mark. Wrong answers get an explanation.
- **Short-answer, cloze and multiple-choice questions**, written in a small Markdown-like format or imported from CSV/TSV.
- **Math in TeX.** Write `$\frac{1}{2}$` and see ½; type `1/2` as your answer and it is accepted.
- **Stats.** Streaks, per-deck progress and accuracy, accuracy by tag, and a due-date forecast.
- **Works offline, stays private.** No account, no telemetry.
- **Anki export** as a tab-separated file with Anki's own import headers.
- **First-class on NixOS**: a flake with a package, dev shell and checks, plus Home Manager and NixOS modules.

## A look at it

The library, with decks and what is due:

```text
┌ Meno · decks ────────────────────────────────────────────────────────────────────────────────────┐
│▶ Cell biology                        6 questions   0 due · 6 new                                 │
│  Maths and physics                   8 questions   0 due · 8 new                                 │
│  test-deck                          20 questions   0 due · 20 new                                │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘

Enter open · n endless · f cards · F all decks · i import · S stats · s settings · D delete · ? help
```

An endless session. A wrong answer shows what was expected and why, and the question will be back shortly:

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

When you end the session, you are scored on improvement:

```text
┌ Endless: Cell biology · results ─────────────────────────────────────────────────────────────────┐
│  Improvement: 100%   you fixed 1 of the 1 question you got wrong                                 │
│  5 new questions learned · 4 right first time · best streak 5                                    │
│  5 of 6 answers correct across 5 questions                                                       │
│  Nothing left unsolved.                                                                          │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘

Enter continue
```

Math is rendered as Unicode text (here from `examples/maths.txt`):

```text
┌ Maths and physics · 8 questions ─────────────────────────────────────────────────────────────────┐
│  What is the area of a circle of radius r?                   new                                 │
│  State the quadratic formula for ax² + bx + c = 0.           new                                 │
│  What is ∑ₖ₌₁ⁿ k?                                            new                                 │
│  What is lim_(x → 0) (sin x)/x?                              new                                 │
│  Einstein's mass-energy relation?                            new                                 │
│  The derivative of eˣ is […].                                new                                 │
│  What is the determinant of (a b; c d)?                      new                                 │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
┌ Question ────────────────────────────────────────────────────────────────────────────────────────┐
│What is the area of a circle of radius r?                                                         │
│Answer: πr²                                                                                       │
│Why: Integrate circumferences: A = ∫₀ʳ 2πx dx = πr².                                              │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

And a stats screen: your streak, accuracy by deck and tag, reviews per day and what is coming due:

```text
┌ Stats ───────────────────────────────────────────────────────────────────────────────────────────┐
│ 1 day streak   ·   6 reviewed today                                                              │
│ Reviews per day count tests and flashcards.                                                      │
│ Deck                     total   new   due  mature  accuracy                                     │
│ Cell biology                 6     1     0       0       83%                                     │
│ Maths and physics            8     8     0       0         -                                     │
│ test-deck                   20    20     0       0         -                                     │
│ reviews, last 14 days (days ago) ─────────────── due, next 7 days ───────────────────────────────│
│                                       ███       ████                                             │
│                                       ███       ████                                             │
│                                       ███       ████                                             │
│                                       █6█       █4██ █1██                                        │
│   12    10     8     6     4     2     0        now   +1   +2   +3   +4   +5   +6                │
│ Accuracy by tag                                                                                  │
│ biology                   83%  (6 reviews)                                                       │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘

Esc back
```

## Install

You need a terminal that supports Unicode. A model server is optional (see [Connecting a model](#connecting-a-model)). Linux is the primary platform; macOS should work; Windows is not a goal yet.

### Nix

With flakes enabled:

```sh
nix run github:kingAJK30/meno              # try it without installing
nix profile install github:kingAJK30/meno  # install it
nix develop                                # a shell with the Rust toolchain, for hacking on it
```

From a checkout, `nix run .` and `nix build` do the same. The flake also exposes an overlay (`overlays.default`) and runs the whole test suite in the sandbox as part of `nix flake check`.

**Home Manager** (`homeModules.default`):

```nix
{
  inputs.meno.url = "github:kingAJK30/meno";
  # ...
  imports = [ inputs.meno.homeModules.default ];

  programs.meno = {
    enable = true;
    settings = {
      llm = { base_url = "http://localhost:11434/v1"; model = "qwen3:8b"; };
      generation.count = 5;
    };
  };
}
```

`settings` is written to `~/.config/meno/config.toml`, which then belongs to Nix and is read-only. Meno notices: the in-app settings screen applies your changes for the current session and tells you they will not persist. Keep API keys out of `settings` (the Nix store is world-readable); set `llm.api_key_env` and export that variable instead.

**NixOS** (`nixosModules.default`): `programs.meno.enable = true;` puts the package on the system path. Per-user settings are better managed with the Home Manager module.

### Without Nix

```sh
git clone https://github.com/kingAJK30/meno.git
cd meno
cargo build --release     # needs Rust 1.80+; SQLite is bundled
./target/release/meno
```

## Quick start

```sh
meno import examples/biology.txt   # a deck file (.txt, .csv or .tsv)
meno                               # open the TUI
```

Then, in the library:

1. Press `Enter` to open **Cell biology**, then `t` for a test, `f` for flashcards, or `n` for an endless session.
2. Press `i` any time to import another deck with the file picker.
3. Press `s` to point Meno at your model server and `t` there to test the connection.

Try `examples/maths.txt` for TeX math and `examples/test-deck.csv` for a CSV deck. Your data lives in `~/.local/share/meno/meno.db` and your settings in `~/.config/meno/config.toml`; `meno paths` prints the real locations on your machine.

## Study modes

All three modes record into the same memory: a question's schedule does not care which mode you answered it in. Press `?` in the library or a deck for in-app help.

### Test

A scored run over a deck, shuffled, with a length you set (default 20). You type an answer, optionally say how sure you are (`1` guessing, `2` fairly sure, `3` certain), and then see whether you were right. A correct answer given with high confidence is scheduled further out than a lucky guess. When the test ends, new questions are generated from what you missed.

`T` on a deck tests only questions with a given tag.

### Flashcards

Shows the questions that are due, then new ones (default 10 per deck per session). Think of the answer, reveal it with `Space`, and rate your recall: `1` Again, `2` Hard, `3` Good, `4` Easy. `F` in the library interleaves all your decks in one session.

### Endless

Press `n` on a deck. There is no length and no confirmation between questions:

- Your questions come first (due, then new, then the rest), mixed with generated ones as they arrive. When you have been through everything, the deck goes round again.
- A question you miss returns after four others, up to three more times, until you get it right.
- New questions are written in the background, aimed at your recent misses, and kept ahead of you. If the model is unavailable you carry on with your own questions.
- A correct answer moves on by itself after a short pause. A wrong answer waits so you can read the explanation.

`Esc` ends it. You are scored on **improvement**: the share of questions you got wrong that you later got right. You also see what you learned, how many weak spots you strengthened, your best streak, and a list of what is still unsolved.

### Keys

| Where | Keys |
|---|---|
| Library | `Enter` open · `n` endless · `f` flashcards · `F` all decks · `i` import · `S` stats · `s` settings · `D` delete deck · `?` help · `q` quit |
| Deck | `n` endless · `t` test · `T` test by tag · `f` flashcards · `g` generate now · `e` export · `E` Anki export · `x` flag · `d` delete question · `Esc` back |
| Test | type and `Enter` to submit · cloze: `Enter` moves between blanks · choice: `↑↓` or `1`-`9` · `1`/`2`/`3` confidence · `y`/`n` overrule the mark · `x` flag · `Esc` ends (answers so far are kept) |
| Flashcards | `Space` reveal · `1` Again · `2` Hard · `3` Good · `4` Easy · `x` flag |
| Endless | `Enter` submit · `Ctrl-G` I don't know · `Ctrl-F` flag this question and skip it · `y`/`n` overrule a wrong mark · `x` flag · `Esc` end and see your score |
| File picker | `↑↓` move · `Enter` open or import · `←` or `Backspace` parent folder · type to filter · `Tab` show all files · `Ctrl-H` hidden files · `~` home · `Esc` cancel |
| Settings | `↑↓` select · `Enter` edit · `s` save · `t` test connection · `Esc` back |

In endless mode, keys do nothing during the pause after a correct answer, and `Enter` on an empty answer is ignored, so a habitual second `Enter` can never answer the next question with nothing.

A **flagged** question is excluded from tests and study until you unflag it. Generated questions are not labelled in the interface, so flag (`x`) or delete (`d`) any that turn out to be wrong.

### How answers are graded

Typed answers are compared after ignoring case, punctuation and leading articles, and small typos in longer words are forgiven. Numbers must match exactly, so `1951` is not a typo for `1950`. If an answer is close but not clearly right (it adds extra words, say), the model is asked to judge it; if no model is reachable, you are asked to mark it yourself. You can overrule any mark with `y`/`n`.

## Writing decks

A deck is a text file. A new `Q:` or `C:` line starts a question; any other line continues the field above it, so prompts and answers can span lines and contain commas.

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

| Line | Meaning |
|---|---|
| `Q:` | A short-answer or multiple-choice question |
| `C:` | A cloze: wrap each blank in `{{double braces}}` |
| `A:` | The answer to a short-answer question |
| `Alt:` | Another accepted answer (repeat for more) |
| `Why:` | An explanation, shown after you answer |
| `Tags:` | Comma-separated tags, on the deck or on a single question |
| `- [x]` / `- [ ]` | The options of a multiple-choice question; exactly one is `[x]` |

Keywords are case-insensitive, and errors name the line they are on. A complete example is in [`examples/biology.txt`](examples/biology.txt).

**CSV and TSV.** `question,answer[,tags]` with an optional `question,answer` header; separate tags with `;`. See [`examples/test-deck.csv`](examples/test-deck.csv).

**Export.** `meno export "Cell biology"` writes the deck format back out (to `Cell_biology.txt`, or wherever `-o` says). `meno export "Cell biology" --anki` writes a tab-separated file that Anki's import dialog understands: short-answer and multiple-choice questions become Basic notes, clozes become Cloze notes, and TeX is converted to Anki's own math syntax.

## Math

Write TeX between dollar signs and Meno shows it as Unicode text:

```text
Q: Solve $ax^2 + bx + c = 0$.
A: $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$
```

appears as `x = (−b ± √(b² − 4ac))/2a`. Inline (`$…$`), display (`$$…$$`), `\(…\)` and `\[…\]` all work. Use `\$` for a literal dollar sign; ordinary prices such as "$5 and $10" are left alone.

Supported: superscripts and subscripts, fractions (simple ones become ½ ¾), roots, Greek letters, `\sum \int \prod \lim` with limits, relations and arrows, set and logic symbols, `\mathbb{R}`, accents like `\vec` and `\hat`, `\text{…}`, `\left…\right`, and matrices, `cases` and `aligned` laid out on one line. A command Meno does not know is shown as written, never dropped.

Your TeX is stored untouched, so exports and edits lose nothing. **Typing answers** is the way you would in a chat: `x^2`, `x²`, `1/2`, `sqrt(x)` and `pi r^2` all match their TeX forms (digits must match exactly). Generated questions are asked to use TeX for math too.

This is Unicode approximation, not typesetting, so there is no stacked two-dimensional layout: a fraction reads `(a+b)/c`.

## Connecting a model

The model is used for three things: writing new questions (and checking them), judging close answers, and explaining wrong ones. Anything that speaks the OpenAI chat API works. For [Ollama](https://ollama.com):

```sh
ollama pull qwen3:8b
```

Meno's defaults already point at `http://localhost:11434/v1` with `qwen3:8b`, which is the model it has been developed and tested against. Open the settings screen (`s`), adjust the server URL and model, and press `t` to test the connection; it lists the models the server offers.

A few practical notes:

- **Reasoning models.** They can spend their whole token budget thinking and return nothing. Meno sends `reasoning_effort: "none"` by default, which Ollama honours (and which makes calls several times faster). If your server rejects that field, set `llm.reasoning_effort` to an empty string.
- **API keys.** For a hosted endpoint, put the key in an environment variable and name it in `llm.api_key_env` (default `MENO_API_KEY`). A literal `llm.api_key` also works but is stored in the config file.
- **HTTPS** works against remote endpoints.
- **Quality.** The same model that writes a question also checks it, so the check catches obvious problems but not every subtle factual error. A larger model, or a different one, makes a better reviewer. On a very small deck a small model tends to paraphrase what you have, and the quality gate will correctly reject most of it.

## Settings

Everything below is in the settings screen (`s`) and in `config.toml`.

| Key | Default | Meaning |
|---|---|---|
| `llm.base_url` | `http://localhost:11434/v1` | OpenAI-compatible base URL |
| `llm.model` | `qwen3:8b` | Model id as the server lists it |
| `llm.api_key_env` | `MENO_API_KEY` | Environment variable holding the API key |
| `llm.api_key` | empty | A literal key; leave empty for local servers |
| `llm.temperature` | `0.7` | |
| `llm.max_tokens` | `4096` | Reply budget |
| `llm.reasoning_effort` | `none` | Sent as `reasoning_effort`; empty omits it |
| `llm.timeout_secs` | `120` | Per request |
| `generation.count` | `5` | Questions generated per request; `0` turns generation off |
| `generation.min_score` | `4` | Verifier score (1-5) required on every criterion |
| `generation.duplicate_threshold` | `0.8` | Text similarity at which a candidate is dropped before verification |
| `study.retention` | `0.9` | Target probability of recall at review time; higher means more frequent reviews |
| `study.new_per_deck` | `10` | New cards introduced per flashcard session |
| `study.interleave` | `true` | Mix decks in flashcard sessions |
| `study.test_length` | `20` | Questions per test |
| `study.ask_confidence` | `true` | Ask "how sure are you?" in tests |
| `study.endless_auto_advance_ms` | `700` | Pause before a correct endless answer moves on; `0` waits for `Enter` |

## Command line

```text
meno [--config FILE] [--db FILE] [COMMAND]

meno                          open the TUI
meno import FILE [--name N]   import a deck (.txt, .csv, .tsv) without opening the TUI
meno export DECK [-o FILE] [--anki]
                              write a deck to a file
meno list                     list decks
meno paths                    print the config and database locations
```

`--config` and `--db` work with every command, which makes it easy to keep separate collections.

## How it works

**Learning science.** The design follows the techniques with the strongest evidence: **retrieval practice** (you answer before you see anything), **spaced practice** (FSRS schedules each question for just before you would forget it), and **interleaving** (decks mix in flashcards and endless sessions). Scheduling uses [FSRS](https://github.com/open-spaced-repetition/rs-fsrs), the same modern algorithm as recent versions of Anki, with your target retention as the one dial.

**Generation.** A model drafts candidates from your deck and your recent misses. Each one is dropped if it is malformed, if it is a near-duplicate by text, or if a second model pass scores it below the threshold on correctness, clarity or answerability, or recognises it as a paraphrase of a question you already have. Survivors are saved into the deck.

**Architecture.** A Cargo workspace of two crates:

- `crates/meno-core`: everything that is not the interface. The deck format, SQLite store, FSRS scheduling, grading, the model client, generation and its quality gate, the endless-session engine, TeX rendering and stats. It has no terminal code.
- `crates/meno`: the [ratatui](https://ratatui.rs) front-end and command line. A study session (`app/run/`) owns all of its own behaviour and reaches the outside world only through a small `RunEnv` interface, so it is tested with plain values and no terminal, database or model.

The reasoning behind the larger decisions is written down in [`docs/adr/`](docs/adr), and the project's vocabulary is in [`GLOSSARY.md`](GLOSSARY.md).

## Known limits

- A terminal cannot typeset images or stacked equations. The core crate has no UI code, so another front-end (a web or desktop one) could be added without touching the logic.
- Generated questions are not visibly marked, by design, so the only defences against a wrong one are the quality gate and your `x` and `d` keys.
- The quality gate uses the same model that wrote the question (see [Connecting a model](#connecting-a-model)).
- Multiple-choice options are always shown in the order you wrote them.
- Anki export is a text file, not an `.apkg` package.
- Linux is the primary platform and macOS is expected to work. There is no continuous integration yet, and Windows is not supported.
- This is version 0.1. It is usable, but young: expect rough edges.

## Development

With Nix, `nix develop` gives you the toolchain. Without it you need Rust 1.80+.

```sh
cargo test --workspace                                  # unit and scenario tests; no model needed
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
nix flake check                                         # also builds and tests the package in the Nix sandbox

# against a real local model (ignored by default):
cargo test -p meno-core --test live_llm -- --ignored --nocapture
```

The suite runs without a model: the model sits behind a trait with a scripted fake, time is an input to the study session, and the app is driven through the same key presses a person would use, against an in-memory store. Live tests exist for the parts a fake cannot judge (what a real model does with the prompts); they honour `MENO_BASE_URL` and `MENO_MODEL`.

Where to look:

| To change… | Start in |
|---|---|
| The deck file format | `crates/meno-core/src/format.rs` |
| Scheduling, grading, the endless engine | `crates/meno-core/src/{schedule,grade,endless}.rs` |
| Question generation and the quality gate | `crates/meno-core/src/generate.rs` |
| TeX rendering | `crates/meno-core/src/tex/` |
| What happens during a test, deck or endless session | `crates/meno/src/app/run/` |
| A screen | `crates/meno/src/app/<screen>.rs` and `crates/meno/src/ui/<screen>.rs` |
| A setting | one entry in `crates/meno/src/settings.rs` |

## Contributing

Issues and pull requests are welcome at [github.com/kingAJK30/meno](https://github.com/kingAJK30/meno). For a bug, say what you did, what you expected and what happened; a deck file that reproduces it helps a lot. For a change:

1. Run the checks in [Development](#development); a pull request should leave tests, clippy and formatting clean.
2. Add a test that fails without your change. Prefer driving behaviour through the interface it belongs to over testing internals.
3. If the change makes or reverses a design decision, record it in `docs/adr/`, and use the terms in [`GLOSSARY.md`](GLOSSARY.md).

## About the name

*Meno* is Plato's dialogue on whether knowledge can be taught. In it, Socrates draws a geometry proof out of an untaught slave boy using nothing but questions, and in doing so answers Meno's famous puzzle: how can you search for something you do not already know? A tool that teaches by asking, and that writes the next question from your last mistake, seemed a fair heir to that scene. (The Greek *menō*, "I remain", fits a tool built around retention.) It is also short, lowercase and easy to type, which matters for a command you run every day.

## License

Meno is released under the [MIT License](LICENSE).

## Acknowledgements

- The FSRS algorithm, by Jarrett Ye and the open-spaced-repetition project, and the [`rs-fsrs`](https://github.com/open-spaced-repetition/rs-fsrs) crate that implements it.
- [ratatui](https://ratatui.rs) and crossterm for the terminal interface; [rusqlite](https://github.com/rusqlite/rusqlite) for storage.
- [Ollama](https://ollama.com) and the Qwen models, used throughout development.
- Plato, for the name and the idea.
