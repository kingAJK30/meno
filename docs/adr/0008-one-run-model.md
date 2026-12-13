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

## Amendment: the run owns its transitions (architecture review)

A second review found the run's rules still lived on `App` (18 `Screen → Phase → Step` destructuring ladders, four hand-bumped job counters, the order `record → top_up → present_next` held in callers' heads) and that the feed's policy was split across four files. Resolved as follows:

- **`Run` owns its transitions.** `Run::on_key`, `on_tick` and the reply handlers take a `RunEnv` and return a `Signal` (`Continue`, `Finish`, `Leave`, `ConfirmEnd`); the host only routes events and acts on the signal.
- **`RunEnv` is the seam**, with two adapters: the app's (store, scheduler, jobs, status bar; `meno-tui/src/app/run_host.rs`) and a recording fake. The whole answer-mark-record-advance loop, the endless feed, and the back-off rules are now tested with plain values (`meno-core/src/session/run/tests.rs`).
- **`Feed` owns the endless policy** and the one answered count (`Questions::answered`); `Run` no longer keeps a second one.
- **`Ask` replaces both the feedback token and the session id** as the one answer to "is this reply still wanted"; `Jobs` owns the pending count, so a spawn cannot go unpaired.
- **A real bug fixed on the way:** if the endless deck ran dry while a back-off was active, the run waited forever, because back-off was measured in answers and none can pass while waiting. Waiting now retries by the clock, and a run with nothing to ask and generation off ends instead of waiting.
- **Item-kind knowledge** (the cloze grammar, accepted and canonical answers, display prompt) lives in the item module, and `Given::describe` sits beside `Given`.

Amended by [0009](0009-web-mode.md): the run model, `Jobs` and `Ask` moved into `meno-core::session` and take front-end-neutral input, so the web front-end reuses them.
