# 0008: One run model for tests, flashcards and endless sessions

Status: accepted

After the endless mode landed, tests and endless sessions were two copies of the same answer-and-feedback loop, told apart by `kind == Endless` checks and a parallel `endless: Option<…>` that always agreed with `kind`. A code-quality review replaced that with one model:

- **`Questions` is where a run's questions come from**: `Fixed` (a queue, for tests and flashcards) or `Stream` (the endless engine). A `Run` holds only the question on screen, as `Phase::Active { item, step }` or `Phase::Waiting`, so "no question yet" is a type and not an invariant someone must remember.
- **`RunKind` answers behaviour questions in one place** (`auto_advances`, `asks_confidence`, `blank_policy`, `ends_without_confirm`, …) instead of every call site comparing against a variant.
- **Answer state is explicit.** `Mark { Judging, Undecided, Decided(bool) }` and `Explanation { Absent, Pending, Ready }` replace a bag of flags that allowed impossible combinations. One `Blank` policy, passed to the answer field, replaces per-question-kind special cases for "do not submit an empty answer".
- **Background results name their asker.** A generation result carries the session id that requested it, and is delivered only if that very run is still on screen. This fixed a real bug: a late reply from an ended endless session could be pushed into the next one.
- **Time is an input.** `Event::Tick` carries an `Instant`, so auto-advance is tested without sleeping.
- **Files follow concerns.** `app/` has a module per screen (state, keys and the key hint together, so hints cannot drift from the keys they describe), `ui/` has a module per screen, and the scenario tests share one harness (`app/tests/support.rs`).

The TeX converter followed the same logic (ADR 0007): TeX is parsed once into a tree and written out by two small styles, so display and grading differ in one place each and matrix cell and row boundaries are real nodes, not control characters smuggled through strings.
