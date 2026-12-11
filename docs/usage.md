# Using Meno

All three study modes record into the same memory: a question's schedule does not care which mode you answered it in. Press `?` in the library or a deck for in-app help.

## Study modes

### Test

A scored run over a deck, shuffled, with a length you set (default 20). You type an answer, optionally say how sure you are (`1` guessing, `2` fairly sure, `3` certain), and then see whether you were right. A correct answer given with high confidence is scheduled further out than a lucky guess. When the test ends, new questions are generated from what you missed.

`T` on a deck tests only questions with a given tag.

### Flashcards

Shows the questions that are due, then new ones (default 10 per deck per session). Think of the answer, reveal it with `Space`, and rate your recall: `1` Again, `2` Hard, `3` Good, `4` Easy. `F` in the library interleaves all your decks in one session.

### Endless

Press `n` on a deck. There is no length and no confirmation between questions:

- Your questions come first (due, then new, then the rest), mixed with generated ones as they arrive. When you have been through everything, the deck goes round again.
- A question you miss returns after four others, up to three more times, until you get it right.
- New questions are written in the background, aimed at your recent misses, and kept ahead of you. If the model is unavailable you carry on with your own questions.
- A correct answer moves on by itself after a short pause. A wrong answer waits so you can read the explanation.

`Esc` ends it. You are scored on **improvement**: the share of questions you got wrong that you later got right. You also see what you learned, how many weak spots you strengthened, your best streak, and a list of what is still unsolved.

## Keys

| Where | Keys |
|---|---|
| Library | `Enter` open · `n` endless · `f` flashcards · `F` all decks · `i` import · `S` stats · `s` settings · `D` delete deck · `?` help · `q` quit |
| Deck | `n` endless · `t` test · `T` test by tag · `f` flashcards · `g` generate now · `e` export · `E` Anki export · `x` flag · `d` delete question · `Esc` back |
| Test | type and `Enter` to submit · cloze: `Enter` moves between blanks · choice: `↑↓` or `1`-`9` · `1`/`2`/`3` confidence · `y`/`n` overrule the mark · `x` flag · `Esc` ends (answers so far are kept) |
| Flashcards | `Space` reveal · `1` Again · `2` Hard · `3` Good · `4` Easy · `x` flag |
| Endless | `Enter` submit · `Ctrl-G` I don't know · `Ctrl-F` flag this question and skip it · `y`/`n` overrule a wrong mark · `x` flag · `Esc` end and see your score |
| File picker | `↑↓` move · `Enter` open or import · `←` or `Backspace` parent folder · type to filter · `Tab` show all files · `Ctrl-H` hidden files · `~` home · `Esc` cancel |
| Settings | `↑↓` select · `Enter` edit · `s` save · `t` test connection · `Esc` back |

In endless mode, keys do nothing during the pause after a correct answer, and `Enter` on an empty answer is ignored, so a habitual second `Enter` can never answer the next question with nothing.

A **flagged** question is excluded from tests and study until you unflag it. Generated questions are not labelled in the interface, so flag (`x`) or delete (`d`) any that turn out to be wrong.

## How answers are graded

Typed answers are compared after ignoring case, punctuation and leading articles, and small typos in longer words are forgiven. Numbers must match exactly, so `1951` is not a typo for `1950`. If an answer is close but not clearly right (it adds extra words, say), the model is asked to judge it; if no model is reachable, you are asked to mark it yourself. You can overrule any mark with `y`/`n`.

## Stats

Press `S` in the library for your streak, per-deck progress and accuracy, accuracy by tag, reviews per day and a due-date forecast.

## Command line

```text
meno [--config FILE] [--db FILE] [COMMAND]

meno                          open the TUI
meno import FILE [--name N]   import a deck (.txt, .csv, .tsv) without opening the TUI
meno export DECK [-o FILE] [--anki]
                              write a deck to a file
meno list                     list decks
meno paths                    print the config and database locations
```

`--config` and `--db` work with every command, which makes it easy to keep separate collections. By default your data lives in `~/.local/share/meno/meno.db` and your settings in `~/.config/meno/config.toml`; `meno paths` prints the real locations.
