# 0014: New, similar questions first

Status: accepted.

A playtest showed Endless repeating questions: a learner who has seen a prompt can answer it by recognising it, which proves nothing. Repeating exactly is right only when the learner is memorising (a term, a date, a formula).

## Decisions

- **Rote or conceptual.** The model says which when it writes a question (`"rote": true|false`), and the answer is kept as a tag, `repeat:exactly` or `repeat:reworded`. The learner can change it in the question editor (the `Tags:` line). With no tag, `endless::is_rote` decides: a cloze, a multiple-choice, or a short answer of three words or fewer that is not asking why/how/compare/explain is rote. Hand-written decks therefore repeat. There is no control for this in the study screen.
- **Facts and variants.** A *fact* is what a question tests, named by the first question written about it (`items.fact_id`); a *variant* is a later question about the same fact in other words. When new questions are saved they are linked to the existing question they most resemble (`meta::link_variants`, trigram similarity at least `SAME_FACT`); one that resembles none starts a fact of its own. Old questions are their own facts, so there is no migration pass.
- **New first.** Unasked questions (generated and the deck's own, alternating) come before anything is repeated. Among them, the one on the concept the learner knows least comes first (ADR 0015).
- **A miss owes a similar new question.** After a few answers the generated question most like the missed one is asked, and a miss makes the feed ask the model for more at once. The generation prompt asks for the same fact in different wording or from another angle, and rotates an angle with each request.
- **Word for word only if rote, and once.** A rote miss is asked again as it was after twice the gap, one time. A conceptual miss is never re-asked word for word while anything else is left.
- **A solid fact is left alone.** A fact answered right, first time, and quickly is not asked about again (nor its variants) while any other fact is available.
- **No repeats in the window.** The same question, or the same words under another id, is not asked within the last five (`NO_REPEAT_WINDOW`) unless the deck is too small, and never twice in a row unless there is only one question.
- **Nothing new: recycle the weakest, and say so.** The most-missed, least recently asked questions first, the solid ones last; the learner is told once that earlier questions are coming back.
- **Generation per deck.** `t` on the deck screen, and a button on the web deck page, turn writing new questions on or off for that deck (`decks.generate`); `study.generate_in_endless` is the default. Off studies the deck as it is, still without back-to-back repeats.
- **Unclear.** `u` (the *This is unclear* button) on a question marks it, records nothing against the learner, drops it from the session, and has the model rewrite it in the background (`generate::reword_question`); the rewrite replaces the text and clears the mark.
- **Follow-up.** When an explanation of a wrong answer is showing, `f` (a box on the web) asks the model one question about it. The reply is shown under the explanation and is not stored.

## What the selector reads from an answer

`policy::Signals`, recorded with every review (`reviews.answer_ms`, `feedback_ms`, `viewed_why`, `followup`): how long the answer took, how long the learner stayed on the feedback, whether the explanation was on screen, whether they asked about it, whether they gave up. All thresholds are constants in `policy.rs`.

- A fast right answer is solid. A slow one is also checked later with a variant.
- A miss's variant comes sooner when the explanation was read, sooner still after a follow-up, and later when the feedback was dismissed in about a second.
- "I don't know" is the strongest miss.
- An unclear question changes nothing about the learner's state.

## Checking it

`endless::adaptive_tests` runs a simulated learner for 300 answers on a deck whose weak topics keep getting new questions, and asserts that they are asked about more than the strong ones, that nothing is asked back to back, and that wording rarely repeats. The weights have not been tuned against real learners; each answer's signals are in the database for that.

## Measured (qwen3:8b on a local Ollama, `tests/live_variants.rs`)

- **Explainer as second judge:** it recognised 4 of 4 right answers worded differently ("O2", "molecular oxygen", "oxygen gas", "it is oxygen") and wrongly accepted 0 of 4 wrong ones.
- **Variants of a missed question:** four came back, all topic-tagged and rote/conceptual-tagged, with trigram similarity to the missed question of 0.08 to 0.13 (a copy would be near 1).
- **Why wrong speed:** 0.4 s with the default settings against 0.2 s asking for no thinking and a short reply. This machine is fast; the gap is larger for a model that thinks before answering, which is the case that was slow on Windows, but that was not measured.

## Second look at wrong answers

A typed answer that the fuzzy grader calls wrong is also put to the model (the judge), unless nothing was typed (giving up) or the question is multiple choice. While it is checked the screen says so, and the explanation is already being written. If the model cannot be reached the answer stays wrong with no message. `study.second_look = false` turns it off (it costs a model call per wrong answer). The explainer is a second safety net: if it finds the answer was right it flips the mark.

Measured on 12 hand-labelled answers (`live_variants::the_second_look_accepts_paraphrases_and_rejects_wrong_answers`): all 5 wrong answers stayed wrong and 5 of 7 right-but-different answers were accepted; the two missed were indirect descriptions ("the gas we breathe in", "the enzyme the protons flow through"). The fuzzy grader alone marked all 7 wrong. A prompt example that I tried at first turned one of those misses into a hit only because the example was the test case, so it was replaced.

## Archives

A `.meno` file carries each question's fact (as the position of the question that began it), its unclear mark, the deck's generation switch and, with progress, the review signals and each concept's mastery. All are optional fields, so older files import unchanged and an older Meno ignores them.

## Update, 2026-12-14: the explainer no longer judges

The explainer used to decide, in the same reply that explained, whether a wrong answer was right after all, and answered with the word `CORRECT` if so (the "Explainer as second judge" result above). With the second look (the judge) in place this was a second, independent verdict on every wrong answer, and a small model either waved wrong answers through or wrote "Your answer is correct…" instead of the one word. `explain_wrong` now only explains a mark that is already wrong; the judge alone corrects a mark. With `study.second_look` off, a wrong typed answer stays wrong until the learner presses `y`.
