# Architecture

## Learning science

The design follows the techniques with the strongest evidence: **retrieval practice** (you answer before you see anything), **spaced practice** (FSRS schedules each question for just before you would forget it), and **interleaving** (decks mix in flashcard and endless sessions). Scheduling uses [FSRS](https://github.com/open-spaced-repetition/rs-fsrs), the same modern algorithm as recent versions of Anki, with your target retention as the one dial.

## Notes

Notes are per-deck source material, stored in SQLite as extracted text only (ADR 0010). Each is split into chunks of about 1,500 characters at paragraph boundaries. A generation request samples a few chunks, preferring the ones used least so far, so repeated requests walk across the whole of the notes. A large request is spread over several groups of chunks, each written by its own model call and told what earlier groups produced. The generated question remembers its note when all its chunks came from one.

## Generation

A model drafts candidates from your deck, your recent misses and, if the deck has notes, a few excerpts of them. With notes the model is told to write only what the excerpts state, and the verifier sees the excerpts too and fails an answer they do not support. Each one is dropped if it is malformed, if it is a near-duplicate by text, or if a second model pass scores it below the threshold on correctness, clarity or answerability, or recognises it as a paraphrase of a question you already have. Survivors are saved into the deck.

## Code layout

A Cargo workspace of three crates:

- `crates/meno-core`: everything that is not the interface. The deck file formats (the `.meno` archive and the older text format), notes and how they are read, the SQLite store, FSRS scheduling, grading, the model client, generation and its quality gate, the endless-session engine, TeX rendering and stats. It has no terminal or browser code, so each front-end is a thin layer over the same logic. That includes the study session itself (`session/run/`): it owns all of its own behaviour, takes front-end-neutral key events, and reaches the outside world only through a small `RunEnv` interface, so it is tested with plain values and no terminal, database or model.
- `crates/meno-tui`: the [ratatui](https://ratatui.rs) front-end and command line (the `meno` binary).
- `crates/meno-web`: the web front-end (started by `meno web`; there is no separate binary), a small [axum](https://github.com/tokio-rs/axum) server with server-rendered pages, [htmx](https://htmx.org) for live updates and a bundled [KaTeX](https://katex.org) that typesets math in the browser (the server only marks where the math is, using the same `meno_core::tex::spans` as the terminal). It drives the same `Run` with key events built from form posts, keeps each session on the server, and delivers background-job replies to the session that asked. Both front-ends share one library and review history. See [ADR 0009](adr/0009-web-mode.md).

The reasoning behind the larger decisions is in [`docs/adr/`](adr), and the project's vocabulary is in [`GLOSSARY.md`](../GLOSSARY.md). To find where to make a change, see [CONTRIBUTING.md](../CONTRIBUTING.md).

## Known limits

- A terminal cannot typeset images or stacked equations.
- Generated questions are not visibly marked, by design, so the only defences against a wrong one are the quality gate and your `e` and `d` keys.
- The quality gate uses the same model that wrote the question.
- Multiple-choice options are always shown in the order you wrote them.
- Anki export is a text file, not an `.apkg` package.
- Notes are text only: figures inside a text PDF are ignored, a scanned PDF is read by OCR, which is fast but makes mistakes on poor scans, and is limited to JPEG, Flate and uncompressed page pictures (a page OCR cannot read goes to the vision model, which is slow), and an image is only as good as the vision model that reads it.
- Questions written from notes are only as faithful as the model. The verifier checks each answer against the excerpt it came from, but it is the same model, so read what it writes.
- A `.meno` file carries your typed answers (as review history) unless you export it to share. Notes in it may be copyrighted; sharing them is your call.
- In `meno web`, notes are read in the background: the upload returns at once and the page updates when they are read. At most two uploads are read at a time; a third is refused until one finishes.
- A PDF or picture that is a decompression bomb is refused by size checks (pixels, and what a compressed picture inflates to), and a file that panics a reader is reported and dropped, but there is no memory limit on the process itself: a hostile file can still make a big request. Run `meno web` for people you trust, behind its token.
- Linux and macOS are tested in CI on every change, and Windows 10/11 is built and tested there too (new in 0.9, so the least-travelled of the three). The terminal app wants a Unicode terminal; on Windows use Windows Terminal. The prebuilt Linux builds need glibc, so Alpine and other musl systems use Docker, Nix or a source build.
- Meno is a single-user tool. `meno web` shares one library between everyone who has its token.
- A public beta (0.9): the data formats (database, `.meno` archives, config) are meant to stay compatible from here, and a newer file is refused by an older Meno with a clear message rather than misread.

## About the name

*Meno* is Plato's dialogue on whether knowledge can be taught. In it, Socrates draws a geometry proof out of an untaught slave boy using nothing but questions, and in doing so answers Meno's puzzle: how can you search for something you do not already know? A tool that teaches by asking, and writes the next question from your last mistake, seemed a fair heir to that scene. (The Greek *menō*, "I remain", fits a tool built around retention.)

## Acknowledgements

- The FSRS algorithm, by Jarrett Ye and the open-spaced-repetition project, and the [`rs-fsrs`](https://github.com/open-spaced-repetition/rs-fsrs) crate that implements it.
- [ratatui](https://ratatui.rs) and crossterm for the terminal interface; [rusqlite](https://github.com/rusqlite/rusqlite) for storage.
- [Ollama](https://ollama.com) and the Qwen models, used throughout development.
- Plato, for the name and the idea.
