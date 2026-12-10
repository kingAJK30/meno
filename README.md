# Meno

A terminal study tool for preparing for tests. Write questions in a plain-text file, take tests, review flashcards on a spaced-repetition schedule, and let a local LLM (any OpenAI-compatible server, such as Ollama or llama.cpp) write more questions from what you got wrong.

- **Tests and flashcards share one memory.** Every answer, from either mode, updates the same [FSRS](https://github.com/open-spaced-repetition/rs-fsrs) schedule for that question.
- **Retrieval practice first.** Tests give no feedback until you answer; you can rate how sure you were, and a lucky guess is scheduled sooner than a confident answer.
- **Endless mode.** Press `n` on a deck and questions just keep coming: your own, mixed with freshly generated ones written in the background from what you are getting wrong. Missed questions return until you get them right. End it with `Esc` and you are scored on how much you improved.
- **Auto-generated questions with a quality gate.** After each test (and continuously in endless mode), new questions are generated in the background, checked by a second model pass (correctness, clarity, answerability, and *paraphrase-duplicates of questions you already have*), and added to the deck. They are not visibly marked, so flag (`x`) or delete (`d`) any that are wrong.
- **Math.** Write TeX between dollar signs and it is shown as Unicode (`x²`, `½`, `√x`, `∑`), and typed answers like `x^2` or `1/2` are accepted.
- **Works offline.** If the model server is down, everything except generation, model grading and explanations still works.

## Install

Nix is the primary route (flakes enabled):

```sh
nix run github:OWNER/meno          # try it
nix profile install github:OWNER/meno
nix develop                          # dev shell with the Rust toolchain
```

Replace `OWNER` with wherever this repository is hosted, or use `nix run .` from a checkout.

**Home Manager** (`homeModules.default`):

```nix
{
  inputs.meno.url = "github:OWNER/meno";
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

`settings` becomes `~/.config/meno/config.toml`. That file is then read-only, so the in-app settings screen applies changes for the session only (and tells you so). Don't put an API key in `settings`; the Nix store is world-readable. Use `llm.api_key_env` and export the variable.

**NixOS** (`nixosModules.default`): `programs.meno.enable = true;`.

**Without Nix:** `cargo build --release` (Rust 1.80+; SQLite is bundled).

## Quick start

```sh
meno import biology.txt     # or: meno import cards.csv
meno                         # open the TUI
```

Data lives in `~/.local/share/meno/meno.db` and settings in `~/.config/meno/config.toml` (`meno paths` prints them; `--config` and `--db` override).

## Deck file format

```text
# Deck: Biology 101
Tags: cells, midterm

Q: What organelle produces most of the cell's ATP?
A: Mitochondria
Alt: mitochondrion
Why: Oxidative phosphorylation happens on the inner membrane.
Tags: organelles

C: Water is {{polar}} because of its {{bent}} shape.

Q: Which of these is a prokaryote?
- [ ] Yeast
- [x] E. coli
- [ ] Amoeba
```

- `Q:` starts a short-answer or multiple-choice question; `C:` starts a cloze with `{{blanks}}`.
- `A:` is the answer, `Alt:` adds another accepted answer, `Why:` is shown after you answer.
- `- [x]` / `- [ ]` lines make a multiple-choice question; exactly one should be `[x]`.
- Lines that match nothing continue the field above, so prompts and answers can span lines and contain commas.
- Keywords are case-insensitive. Errors name the line.
- **CSV/TSV:** `question,answer[,tags separated by ;]`, optional `question,answer` header.

Export back to this format with `meno export "Biology 101"`, or to Anki with `meno export "Biology 101" --anki`. The Anki file is tab-separated with import headers; in Anki use File → Import. Short-answer and multiple-choice become Basic notes, clozes become Cloze notes.

## Keys

| Where | Keys |
|---|---|
| Library | `Enter` open · `n` endless · `f` flashcards · `F` all decks, interleaved · `i` import (file picker) · `S` stats · `s` settings · `D` delete · `?` help · `q` quit |
| Deck | `n` endless · `t` test · `T` test by tag · `f` flashcards · `g` generate now · `e` export · `E` Anki export · `x` flag · `d` delete question · `Esc` back |
| Test | type, `Enter` to submit · cloze: `Enter` moves between blanks · choice: `↑↓` or `1`-`9` · then `1`/`2`/`3` for confidence · `y`/`n` overrides the mark · `x` flags the question |
| Flashcards | `Space` reveals · `1` Again · `2` Hard · `3` Good · `4` Easy · `x` flag |
| Endless | type, `Enter` to submit · a correct answer moves on by itself · a wrong one waits (`Enter` for the next) · `y`/`n` overrides the mark · `x` flags the question · `Esc` ends the session and shows your improvement |
| File picker | `↑↓` move · `Enter` opens a folder or imports a file · `←`/`Backspace` parent folder · type to filter · `Tab` all files · `Ctrl-H` hidden files · `~` home · `Esc` cancel |
| Anywhere | `Esc` ends a session (answers so far are kept) · `Ctrl-C` quits |

A **flagged** question is excluded from tests and study until you unflag it. Generated questions are not labelled, so use it on any question that turns out to be wrong.


## Endless mode

Open a deck and press `n`. There is no length and no confirmation between questions:

- Your deck's questions come first (due ones, then new ones, then the rest), mixed with generated questions as they become available. When you have been through everything, the deck goes round again.
- A question you miss comes back after a few others, until you answer it correctly (up to three more tries).
- New questions are written in the background, aimed at what you have been getting wrong, and kept ahead of you so you are not kept waiting. If the model server is down you simply carry on with your own questions.
- No confidence prompt. Correct answers move on by themselves; wrong answers wait so you can read the explanation.

When you end the session you are scored on **improvement**: the share of the questions you got wrong that you later got right. You also see how many new questions you learned, how many weak spots you strengthened, how many you got right first time, and your best streak, plus a list of what is still wrong. Every answer also updates the same spaced-repetition schedule as tests and flashcards.

## Math (TeX)

Write mathematics as TeX between dollar signs and Meno shows it as Unicode text:

```text
Q: Solve $ax^2 + bx + c = 0$.
A: $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$
```

appears as `x = (−b ± √(b² − 4ac))/2a`. `$…$` is inline, `$$…$$` is display, and `\(…\)` and `\[…\]` work too. Use `\$` for a literal dollar sign; ordinary prices such as "$5 and $10" are left alone.

Supported: superscripts and subscripts (`x^2`, `a_{i+1}`, ² ₙ), fractions (`\frac`, with ½ ¾ for simple ones), roots, Greek letters, `\sum \int \prod \lim` with limits, relations and arrows (`\leq \neq \approx \to \Rightarrow`), set and logic symbols, `\mathbb{R}`, accents (`\vec \hat \bar`), `\text{…}`, `\left…\right`, and matrices/`cases`/`aligned` laid out inline. A command Meno does not know is shown as written, never dropped.

- Your TeX is stored untouched, so exports and edits are lossless. Only the display converts.
- **Typing answers:** you type math the way you would in a chat: `x^2`, `x²`, `1/2`, `sqrt(x)`, `pi r^2` all match. Digits must match exactly.
- **Anki export** converts to Anki's own math syntax, so Anki typesets it properly.
- Generated questions are asked to use TeX for math, so they render the same way.
- **Limit:** this is Unicode approximation, not typesetting. There is no stacked two-dimensional layout, so a fraction reads `(a+b)/c` and a matrix `(a b; c d)`.
## How grading works

Typed answers are compared after ignoring case, punctuation and leading articles. Small typos are forgiven in longer words, and numbers must match exactly. If the answer is close but not clearly right (for example it adds extra words), the model is asked to judge; if it is unreachable you are asked to mark it yourself. You can always override with `y`/`n`.

## Settings

All of these are in the in-app settings screen (`s`), and in `config.toml`:

| Key | Default | Meaning |
|---|---|---|
| `llm.base_url` | `http://localhost:11434/v1` | OpenAI-compatible base URL |
| `llm.model` | `qwen3:8b` | model id as the server lists it |
| `llm.api_key_env` | `MENO_API_KEY` | environment variable holding the key (preferred) |
| `llm.api_key` | empty | literal key; leave empty for local servers |
| `llm.temperature` | `0.7` | |
| `llm.max_tokens` | `4096` | reply budget |
| `llm.reasoning_effort` | `none` | sent as `reasoning_effort`. Reasoning models otherwise spend the whole budget thinking and return nothing. Set `""` for servers that reject the field. |
| `llm.timeout_secs` | `120` | |
| `generation.count` | `5` | questions generated after each test; `0` turns it off |
| `generation.min_score` | `4` | verifier score (1-5) needed on every criterion |
| `generation.duplicate_threshold` | `0.8` | text similarity at which a candidate is dropped before verification |
| `study.retention` | `0.9` | target recall probability; higher means more frequent reviews |
| `study.new_per_deck` | `10` | new cards introduced per flashcard session |
| `study.interleave` | `true` | mix decks in flashcard sessions |
| `study.test_length` | `20` | questions per test |
| `study.ask_confidence` | `true` | ask "how sure are you?" before showing the result |
| `study.endless_auto_advance_ms` | `700` | endless mode: pause before a correct answer moves on by itself; `0` waits for Enter |

Use `t` on the settings screen to test the connection.

## Known limits

- The terminal is a poor fit for images and equations. The core crate is UI-free, so another front-end can be added.
- The quality gate uses the same model that wrote the questions, so it catches obvious problems but not all subtle factual errors. On a very small deck a small model will mostly paraphrase what you have and the gate will (correctly) reject most of it. Flag and delete anything wrong.
- Multiple-choice options are shown in the order you wrote them.
- Anki export is a text file, not an `.apkg`.

## Development

```sh
nix develop
cargo test --workspace                       # unit and scenario tests, no model needed
cargo clippy --workspace --all-targets -- -D warnings
nix flake check                              # includes the sandboxed package build

# against a real local model (ignored by default):
cargo test -p meno-core --test live_llm -- --ignored --nocapture
```

Layout: `crates/meno-core` (format, SQLite store, FSRS, grading, LLM client, generation, endless engine, TeX, stats; no UI) and `crates/meno` (ratatui front-end and CLI: `app/` holds state and keys per screen, `ui/` the drawing). Domain terms are in `GLOSSARY.md`; decisions in `docs/adr/`.
