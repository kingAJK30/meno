# 0012: Explain the mistake, cite the source, steer the generator

Status: accepted.

Questions the model wrote carried a one-sentence `explanation`, written at the same moment as the question and shown after every answer. It was the same sentence whatever you had typed, it cost tokens on every candidate, and it could disagree with the learner's own notes.

## Decisions

- **The explanation is written for the answer.** A wrong answer is explained by `generate::explain_wrong`, which is given the learner's answer and, when the question was written from a note, the passage of that note. Generation no longer asks for an explanation and ignores one if the model sends it. The `explanation` field stays in the data model, the `.meno` archive and the deck-file format (`Why:`), so existing decks and hand-written files keep working; a flashcard's back still shows a `Why:` someone wrote. No migration.
- **The source passage is found, not stored.** `Store::citation` takes the note an item is linked to (`items.note_id`, already recorded) and picks the sentence that shares the most words with the question and its answers (answer words count double). Nothing new is stored, so every question written from a note before this change has a citation too. The cost is that the passage is a best match, not a record of which excerpt the model saw; a question whose note has nothing like it is cited by filename alone.
- **Difficulty and question types belong to the deck.** A deck's `Style` (difficulty: any of easy, medium, hard, empty matching the deck; types: any of short, cloze, choice, empty meaning all) is two columns on `decks`, set on the deck screen before studying and carried in the `.meno` manifest (optional, so older archives import as the default). Every generation request for the deck reads it (first batch, regeneration, after a test, endless), so one deck can ask for hard fill-in-the-blank while another stays at the default. They are deliberately not global settings: what suits a language deck does not suit a physics one. The model is told what to write, and a candidate of a type that was not asked for is dropped anyway. `GenerationConfig` carries the style for the one request (not read from or written to the config file).
- **Edit and delete reach into a session through the run.** `e` returns `Signal::Edit(id)`, which each front end answers with its own editor; the saved text comes back through `Run::item_edited`, which updates the copy on screen and every copy still waiting in the stream. `d` needs two presses (a slip of the finger loses a question for good) and leaves no review.

## Measured

With `qwen3:8b` on Ollama and two ~1,500-character chunks of notes (`cargo test -p meno-core --test live_style -- --ignored --nocapture`), six questions per level, the same model rating each question blind from 1 (recall) to 5 (reasoning), over three runs:

| Asked for | Mean blind rating |
|---|---|
| easy | 1.9 |
| medium | 2.7 |
| hard | 2.7 |

Easy is clearly separated from the other two. **Medium and hard are not distinguishable** at this model size: asking for hard gets more *why* and *what happens if* questions, but not reliably harder ones. Describing the levels was not enough for an 8B model; a worked example of one fact asked three ways, and allowing hard answers to follow from the notes instead of being quoted, were what moved it. A larger model is expected to do better; this has not been measured. With three short paragraphs of notes nothing but recall came back at any level, so the level is only as good as the material. Types are exact: every accepted question was of the type asked for, because the rest are dropped.

The same runs found that a reply with one JSON slip lost the whole batch (1 request in 8 at the default prompt, 4 in 8 at hard). Parsing now keeps the questions that are well-formed (0 in 8 for both afterwards).

## Not done

- Difficulty and types cannot be changed from inside a session; leave it, change the deck's style and start again.
- Questions already in the deck are not re-levelled; the style only steers new ones.
- The stats screen shows accuracy by type but does not suggest a mix.
