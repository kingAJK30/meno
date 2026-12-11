# Contributing to Meno

Issues and pull requests are welcome.

## Reporting a bug

Say what you did, what you expected and what happened. A deck file that reproduces it helps a lot.

## Setting up

With Nix, `nix develop` gives you the toolchain. Without it you need Rust 1.80+.

```sh
cargo test --workspace                                  # unit and scenario tests; no model needed
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
nix flake check                                         # also builds and tests the package in the Nix sandbox

# against a real local model (ignored by default):
cargo test -p meno-core --test live_llm -- --ignored --nocapture
```

The suite runs without a model: the model sits behind a trait with a scripted fake, time is an input to the study session, and the app is driven through the same key presses a person would use, against an in-memory store. Live tests cover what a fake cannot judge (what a real model does with the prompts); they honour `MENO_BASE_URL` and `MENO_MODEL`.

## Making a change

1. Run the checks above; a pull request should leave tests, clippy and formatting clean.
2. Add a test that fails without your change. Prefer driving behaviour through the interface it belongs to over testing internals.
3. If the change makes or reverses a design decision, record it in [`docs/adr/`](docs/adr), and use the terms in [`GLOSSARY.md`](GLOSSARY.md).

## Where to look

| To change… | Start in |
|---|---|
| The deck file format | `crates/meno-core/src/format.rs` |
| Scheduling, grading, the endless engine | `crates/meno-core/src/{schedule,grade,endless}.rs` |
| Question generation and the quality gate | `crates/meno-core/src/generate.rs` |
| TeX rendering | `crates/meno-core/src/tex/` |
| What happens during a test, deck or endless session | `crates/meno-core/src/session/run/` |
| A terminal screen | `crates/meno-tui/src/app/<screen>.rs` and `crates/meno-tui/src/ui/<screen>.rs` |
| A web page | `crates/meno-web/src/view.rs` (HTML) and `crates/meno-web/src/routes.rs` (handlers) |
| Web sessions, login and the origin check | `crates/meno-web/src/{state,auth}.rs` |
| A setting | one entry in `crates/meno-core/src/settings.rs`; both front-ends pick it up |

For the bigger picture, read [docs/architecture.md](docs/architecture.md).
