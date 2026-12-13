# Contributing to Meno

Issues and pull requests are welcome.

## Reporting a bug

Say what you did, what you expected and what happened. A deck file that reproduces it helps a lot.

## Setting up

With Nix, `nix develop` gives you the toolchain. Without it you need Rust 1.89+.

```sh
cargo test --workspace                                  # unit and scenario tests; no model needed
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
nix flake check                                         # also builds and tests the package in the Nix sandbox
packaging/test.sh                                       # the install scripts and package templates, against a pretend GitHub

# against a real local model (ignored by default):
cargo test -p meno-core --test live_llm -- --ignored --nocapture
```

The dev shell includes Tesseract (English and Spanish) so the one test that runs the real engine does not skip; without it that test says so and passes. `MENO_TRACE_INGEST=1` shows where reading notes spends its time.

The note extractors are tested with small files built in the tests, and the archive with round trips. There is no PDF fixture: the PDF reader is a library, and the tests check that a broken one is an error and not a crash.

The suite runs without a model: the model sits behind a trait with a scripted fake, time is an input to the study session, and the app is driven through the same key presses a person would use, against an in-memory store. Live tests cover what a fake cannot judge (what a real model does with the prompts); they honour `MENO_BASE_URL` and `MENO_MODEL`.

## Making a change

1. Run the checks above; a pull request should leave tests, clippy and formatting clean.
2. Add a test that fails without your change. Prefer driving behaviour through the interface it belongs to over testing internals.
3. If the change makes or reverses a design decision, record it in [`docs/adr/`](docs/adr), and use the terms in [`GLOSSARY.md`](GLOSSARY.md).

## Where to look

| To change… | Start in |
|---|---|
| The `.meno` archive and importing deck files | `crates/meno-core/src/{archive,deckfile}.rs` |
| The older text deck format | `crates/meno-core/src/format.rs` |
| Reading notes (extractors, chunking) and storing them | `crates/meno-core/src/{ingest,notes}.rs` |
| Scheduling, grading, the endless engine | `crates/meno-core/src/{schedule,grade,endless}.rs` |
| Question generation and the quality gate | `crates/meno-core/src/generate.rs`; requests and background jobs in `session/jobs.rs` |
| TeX rendering | `crates/meno-core/src/tex/` |
| What happens during a flashcard or endless session | `crates/meno-core/src/session/run/` |
| A terminal screen | `crates/meno-tui/src/app/<screen>.rs` and `crates/meno-tui/src/ui/<screen>.rs` |
| A web page | `crates/meno-web/src/view.rs` (HTML) and `crates/meno-web/src/routes.rs` (handlers) |
| Web sessions, login and the origin check | `crates/meno-web/src/{state,auth}.rs` |
| A setting | one entry in `crates/meno-core/src/settings.rs`; both front-ends pick it up |

For the bigger picture, read [docs/architecture.md](docs/architecture.md).
