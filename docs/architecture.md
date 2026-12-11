# Architecture

## Learning science

The design follows the techniques with the strongest evidence: **retrieval practice** (you answer before you see anything), **spaced practice** (FSRS schedules each question for just before you would forget it), and **interleaving** (decks mix in flashcard and endless sessions). Scheduling uses [FSRS](https://github.com/open-spaced-repetition/rs-fsrs), the same modern algorithm as recent versions of Anki, with your target retention as the one dial.

## Generation

A model drafts candidates from your deck and your recent misses. Each one is dropped if it is malformed, if it is a near-duplicate by text, or if a second model pass scores it below the threshold on correctness, clarity or answerability, or recognises it as a paraphrase of a question you already have. Survivors are saved into the deck.

## Code layout

A Cargo workspace of two crates:

- `crates/meno-core`: everything that is not the interface. The deck format, SQLite store, FSRS scheduling, grading, the model client, generation and its quality gate, the endless-session engine, TeX rendering and stats. It has no terminal code, so another front-end could be added without touching the logic.
- `crates/meno`: the [ratatui](https://ratatui.rs) front-end and command line. A study session (`app/run/`) owns all of its own behaviour and reaches the outside world only through a small `RunEnv` interface, so it is tested with plain values and no terminal, database or model.

The reasoning behind the larger decisions is in [`docs/adr/`](adr), and the project's vocabulary is in [`GLOSSARY.md`](../GLOSSARY.md). To find where to make a change, see [CONTRIBUTING.md](../CONTRIBUTING.md).

## Known limits

- A terminal cannot typeset images or stacked equations.
- Generated questions are not visibly marked, by design, so the only defences against a wrong one are the quality gate and your `x` and `d` keys.
- The quality gate uses the same model that wrote the question.
- Multiple-choice options are always shown in the order you wrote them.
- Anki export is a text file, not an `.apkg` package.
- Linux is the primary platform and macOS is expected to work. There is no continuous integration yet, and Windows is not supported.
- This is version 0.1. It is usable, but young: expect rough edges.

## About the name

*Meno* is Plato's dialogue on whether knowledge can be taught. In it, Socrates draws a geometry proof out of an untaught slave boy using nothing but questions, and in doing so answers Meno's puzzle: how can you search for something you do not already know? A tool that teaches by asking, and writes the next question from your last mistake, seemed a fair heir to that scene. (The Greek *menō*, "I remain", fits a tool built around retention.)

## Acknowledgements

- The FSRS algorithm, by Jarrett Ye and the open-spaced-repetition project, and the [`rs-fsrs`](https://github.com/open-spaced-repetition/rs-fsrs) crate that implements it.
- [ratatui](https://ratatui.rs) and crossterm for the terminal interface; [rusqlite](https://github.com/rusqlite/rusqlite) for storage.
- [Ollama](https://ollama.com) and the Qwen models, used throughout development.
- Plato, for the name and the idea.
