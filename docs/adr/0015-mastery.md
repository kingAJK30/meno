# 0015: Mastery is the measure of progress

Status: accepted.

Percent correct rewards answering what is already known. Mastery measures what the learner has shown they know, by topic.

## Decisions

- **Concepts.** When the model writes a question it names one or two short topics from the notes (`"concepts": [...]`), kept as `concept:Name` tags. The prompt lists the names the deck already uses, so topics are reused, and a new name appears only for a new topic. A question with two concepts combines them.
- **Mastery per concept** (`concept_state`, 0 to 1). Each answer moves every concept of its question (`mastery::updated`): a right answer raises it by an amount scaled by confidence (fast right answers count fully, slow ones less) and by the question's weight; a wrong one lowers it, "I don't know" most.
- **Questions are not equal** (`mastery::weight`): multiple choice counts half (it can be guessed), a cloze a little less than a short answer, a why/how question 30% more, one that combines concepts 20% more, and a question answered before only a quarter, because recognising it proves little.
- **It fades.** Mastery halves after sixty days without a right answer.
- **It steers.** The selector asks about the weakest concept first (ADR 0014), and a request for new questions names the weakest concept as the one to write most about.
- **It is the headline.** The deck screen and page list each concept with a bar, the stats screens lead with it, and the library statistics have a mastery column.

Decks written by hand have no concepts, so show no mastery until generated questions arrive.
