# Glossary

- **Deck**: a named collection of items on one subject. Imported from and exported to a text file; canonical copy lives in the database.
- **Item**: one question with its answer(s). Kinds: short-answer, cloze, multiple-choice. The unit that has a memory state.
- **Memory state**: the FSRS state (stability, difficulty, due date) for one item. Shared by tests and flashcards.
- **Review**: one recorded recall attempt on an item, from either a test or a flashcard session. Updates the memory state.
- **Test**: a scored session over a filtered set of items, with immediate feedback. Its attempts are reviews.
- **Flashcard session**: a session over due items; reveal the answer, then rate Again/Hard/Good/Easy.
- **Grade**: the correctness verdict for a typed answer. Produced by fuzzy match, then the LLM judge, and always overridable by the user.
- **Generated item**: an item written by the LLM. Stored with `source = ai` but not visibly marked in the UI; can be flagged or deleted in one keypress.
- **Generation**: background job producing new AI items after a test: generate, verify, dedupe, insert.
- **Verifier**: the second LLM pass that scores a generated item's correctness, clarity and answerability, and flags it if it repeats one of the closest existing items.
- **Deck file**: the Markdown-like text interchange format for a deck.
- **Endless session**: an open-ended study mode that mixes the deck with generated questions, returns missed ones, and ends when the learner chooses. See ADR 0006.
- **Improvement**: an endless session's score: the percentage of questions answered wrongly at some point that were later answered correctly.
- **File picker**: the in-app browser for choosing a deck file to import.
