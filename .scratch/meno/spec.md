# Meno v1 spec

TUI study tool: import decks from text, take tests, review flashcards with FSRS, auto-generate more questions with a local OpenAI-compatible LLM. See `GLOSSARY.md` and `docs/adr/`.

Decisions: Rust + ratatui + SQLite (DB canonical); Markdown-like deck format + CSV/TSV import; short-answer, cloze and multiple-choice; shared FSRS state; fuzzy-then-LLM grading with override; immediate test feedback; auto-generation (default 5) in background with verifier, dedupe, AI badge, flag/delete; TOML config + settings screen, offline-tolerant; Linux first, Nix first-class; v1 includes stats, confidence rating, cross-deck interleaving, Anki export.
