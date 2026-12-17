# 0016: A deck's mastery is kept under a short, closed list of categories

Status: accepted. Changes ADR 0015, which let the model name a new topic for every question.

In use, the model named many narrow topics ("Ohm's law", "Voltage and current", "Resistance of wires"), which made mastery a long list that said little, and gave the learner no way to tidy it.

## Decisions

- **A closed list.** When questions are first written from a deck's notes, the model proposes four to eight broad categories (`categories::propose_categories`) from a sample of the notes. They are saved with the deck (`categories` table). From then on a question goes under exactly one of them: the prompt lists them and asks for one, and a name that is not on the list is replaced by the listed category the question is closest to, the emptiest when none is close (`categories::file_under`). The model can no longer invent one.
- **The learner owns the list.** On the deck screen: `c` adds one, `r` renames it (a name that already exists merges the two: the questions move, and mastery is combined weighted by how many answers each had), `d` deletes it and moves its questions to a category the learner names, or to none, and `T` asks the model to group many narrow topics into a few broad ones, shown for a yes before anything changes. A deck with more than ten topics is offered the merge when it is opened.
- **Chosen from all of the notes.** The model is shown 28 excerpts spread evenly from the start to the end of the notes and told to cover everything, and a bigger document is allowed more categories (4 to 8 for a few pages, up to 12 for a long one such as a course description). The first batch of questions is spread over the whole document too. When notes are added to a deck that has categories, the next batch of questions first checks them and adds any the new notes need; `P` does the same on demand.
- **Nothing new in storage for the questions.** A category is still the `concept:Name` tag and a `concept_state` row (ADR 0015); the `categories` table only fixes which names are allowed, and their order. A deck without a saved list shows the concepts its questions carry, and its first edit keeps them as its list, so decks made before this work as they did.
- **Coverage first.** The selector picks, among the next candidates, the category asked about least in this run, and the weakest of those (`endless::choose`); the generator is told how many questions each category has and to write most about the thinnest.
- **Critique makes rules.** `c` after an answer takes a short note ("no date questions"), saves it as a standing rule of the deck (`Style::avoid`, at most twelve, listed under `m` where one can be removed), removes the question and writes another under the rule.

The web version shows categories as before and does not manage them yet.
