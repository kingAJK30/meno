# Decks

A deck is a set of questions, optionally with the notes they were written from. The usual way to make one is to [give Meno your notes](usage.md#making-a-deck-from-your-notes). A deck moves between machines, and into and out of Meno, as a `.meno` file.

## The .meno file

A `.meno` file is a zip archive holding one whole deck:

```text
manifest.json     the deck, its questions, and (optionally) your progress
notes/1.txt …     the extracted text of each note
```

The manifest is JSON with a `format` and a `version`, so other tools can read it and Meno can refuse a file from a newer version with a clear message. It holds each question (its kind, answers, explanation, tags, whether it was generated, and which note it came from) and, unless you leave them out, each question's **progress**: its memory state and the full history of your answers. Unzip it and look.

- **Export** (`e` on a deck, then `b`; `meno export DECK`; or the *Export* control on the web page) writes a `.meno` file with your progress, which makes it a backup that restores everything. `e` asks what kind: a backup, a copy to share, or a file for Anki.
- **Export to share** (`e` then `s`; `meno export DECK --no-progress`; or *to share* in the web export control) leaves out progress, and with it the answers you typed. Questions and notes are still included, so check you have the right to share the notes.
- **Import** (`N` then `f`, `meno import FILE`, or the upload form) creates a new deck. If a deck of that name already exists you are asked whether to **replace** it (its history is lost) or import beside it as a new deck named `Name (2)`. Decks are never merged. Importing is all or nothing.
- A newer Meno's file is refused; an older Meno's file is always read.

Notes you add are stored as text only, not as the original files, so a deck file is also text only.

## Text format (import only)

Before `.meno`, a deck was a text file. Meno still reads it, so existing files and [`examples/`](../examples) keep working, but it can no longer be written back out: use `.meno` for that, or write the questions by hand and import them. It carries questions only, no notes and no progress.

A text deck is a file where a new `Q:` or `C:` line starts a question; any other line continues the field above it. Prompts and answers can span lines and contain commas.

```text
# Deck: Cell biology
Tags: biology

Q: What organelle produces most of the cell's ATP?
A: Mitochondria
Alt: mitochondrion
Why: Oxidative phosphorylation happens on the inner membrane.

C: The {{nucleus}} stores the cell's DNA.

Q: Which of these is a prokaryote?
- [ ] Yeast
- [x] E. coli
- [ ] Amoeba
```

| Line | Meaning |
|---|---|
| `Q:` | A short-answer or multiple-choice question |
| `C:` | A cloze: wrap each blank in `{{double braces}}` |
| `A:` | The answer to a short-answer question |
| `Alt:` | Another accepted answer (repeat for more) |
| `Why:` | An explanation, shown on a flashcard's back. Questions the model writes have none: when you get one wrong, the model explains your answer then |
| `Tags:` | Comma-separated tags, on the deck or on a single question |
| `- [x]` / `- [ ]` | The options of a multiple-choice question; exactly one is `[x]` |

Keywords are case-insensitive, and errors name the line they are on. A complete example is in [`examples/biology.txt`](../examples/biology.txt).

## CSV and TSV (import only)

`question,answer[,tags]` with an optional `question,answer` header; separate tags with `;`. See [`examples/test-deck.csv`](../examples/test-deck.csv).

## Anki

`meno export "Cell biology" --anki` writes a tab-separated file that Anki's import dialog understands: short-answer and multiple-choice questions become Basic notes, clozes become Cloze notes, and TeX is converted to Anki's own math syntax. It is a text file, not an `.apkg` package, and it is one-way: Anki files cannot be imported back.

## Math

Write TeX between dollar signs. The terminal app shows it as Unicode text and `meno web` typesets it with KaTeX (see [`examples/maths.txt`](../examples/maths.txt)):

```text
Q: Solve $ax^2 + bx + c = 0$.
A: $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$
```

appears as `x = (−b ± √(b² − 4ac))/2a`. Inline (`$…$`), display (`$$…$$`), `\(…\)` and `\[…\]` all work. Use `\$` for a literal dollar sign; ordinary prices such as "$5 and $10" are left alone.

Supported: superscripts and subscripts, fractions (simple ones become ½ ¾), roots, Greek letters, `\sum \int \prod \lim` with limits, relations and arrows, set and logic symbols, `\mathbb{R}`, accents like `\vec` and `\hat`, `\text{…}`, `\left…\right`, and matrices, `cases` and `aligned` laid out on one line. A command Meno does not know is shown as written, never dropped.

Your TeX is stored untouched, so exports and edits lose nothing. When **typing answers**, write them the way you would in a chat: `x^2`, `x²`, `1/2`, `sqrt(x)` and `pi r^2` all match their TeX forms (digits must match exactly). Generated questions are asked to use TeX for math too.

In the terminal this is Unicode approximation, not typesetting, so there is no stacked two-dimensional layout: a fraction reads `(a+b)/c`. The browser typesets real two-dimensional math, so the list above describes the terminal; KaTeX supports [a much larger set](https://katex.org/docs/supported.html) and shows an unsupported command in red rather than dropping it.
