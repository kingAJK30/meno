# 0014: New, similar questions first

Status: accepted.

A playtest showed Endless repeating questions: a learner who has seen a prompt can answer it by recognising it, which proves nothing. Repeating exactly is right only when the learner is memorising (a term, a date, a formula).

## Decisions

- **Rote or conceptual, worked out from the question.** `endless::is_rote`: a cloze, a multiple-choice, or a short answer of three words or fewer that is not asking why/how/compare/explain is *rote*; anything else is *conceptual*. Nothing is stored and there is no new control in the study screen.
- **New first.** Unasked questions (generated and the deck's own, alternating) come before anything is repeated. A question answered right the first time is *known* and is recycled last.
- **A miss owes a similar new question.** After four answers the next generated question is asked in its place, and a miss makes the feed ask the model for one at once. The generation prompt asks for the same fact in different wording or from another angle (an example, a cause, a comparison), and rotates an angle with each request.
- **Word for word only if rote, and once.** A rote miss is asked again as it was after eight answers, one time. A conceptual miss is never re-asked word for word while anything else is left.
- **No repeats in the window.** The same question, or the same words under another id, is not asked within the last five (`NO_REPEAT_WINDOW`) unless the deck is too small, and never twice in a row unless there is only one question.
- **Nothing new: recycle the weakest.** The most-missed, least recently asked questions first; known ones last.
- **Generation can be turned off**: `study.generate_in_endless = false`.

## Not yet done

Tracking a *fact* with its variants in the database, tagging rote or conceptual with the model, editing the tag, per-deck generation switch, using time spent on the feedback screen, and concept Mastery are planned, not built. The selector above is the part that does not need new storage.
