# 0006: Endless sessions

Status: accepted

A third study mode alongside Test and Flashcards. Press `n` on a deck: questions keep coming with no confirmation step and no fixed end; `Esc` ends it.

- **Stream.** The deck's own questions (due first, then never-seen, then the rest) are mixed with generated ones, alternating when both are available. Generation runs in the background and keeps a small buffer ahead of the learner (requested when fewer than 2 are waiting), so the learner is not made to wait. When every question has been asked the deck goes round again, shuffled, so the session cannot run dry even with the model offline.
- **Missed questions return.** A miss comes back after four other answers, up to three times, until it is answered correctly. New generated questions are seeded by the session's recent misses.
- **No friction.** No "how sure are you" prompt. A correct answer moves on by itself after a short pause (`study.endless_auto_advance_ms`, 0 to wait for Enter); a wrong answer waits so the explanation can be read.
- **Scoring is improvement.** The headline is the share of missed questions that were later answered correctly ("wrong, then right"). Secondary lines: newly learned, previously weak now right, right first time, best streak. Questions still wrong at the end are listed. A session with no mistakes says so, since there was nothing to improve.
- **One memory.** Answers feed the same FSRS state as tests and flashcards (session mode `endless`).
- **Generated questions are kept.** As in ADR 0005 they are added to the deck after the quality gate.
- **Failure behaviour.** If the model is unreachable the session carries on with the deck's own questions and does not retry for ten answers. If a batch yields nothing usable it backs off for three.

The engine is `meno_core::endless::Stream`, UI-free and tested without a terminal.
