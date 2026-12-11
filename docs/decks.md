# Decks

## Text format

A deck is a text file. A new `Q:` or `C:` line starts a question; any other line continues the field above it, so prompts and answers can span lines and contain commas.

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
| `Why:` | An explanation, shown after you answer |
| `Tags:` | Comma-separated tags, on the deck or on a single question |
| `- [x]` / `- [ ]` | The options of a multiple-choice question; exactly one is `[x]` |

Keywords are case-insensitive, and errors name the line they are on. A complete example is in [`examples/biology.txt`](../examples/biology.txt).

## CSV and TSV

`question,answer[,tags]` with an optional `question,answer` header; separate tags with `;`. See [`examples/test-deck.csv`](../examples/test-deck.csv).

## Export

`meno export "Cell biology"` writes the deck format back out (to `Cell_biology.txt`, or wherever `-o` says). `meno export "Cell biology" --anki` writes a tab-separated file that Anki's import dialog understands: short-answer and multiple-choice questions become Basic notes, clozes become Cloze notes, and TeX is converted to Anki's own math syntax. It is a text file, not an `.apkg` package.

## Math

Write TeX between dollar signs. The terminal app shows it as Unicode text and `meno-web` typesets it with KaTeX (see [`examples/maths.txt`](../examples/maths.txt)):

```text
Q: Solve $ax^2 + bx + c = 0$.
A: $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$
```

appears as `x = (−b ± √(b² − 4ac))/2a`. Inline (`$…$`), display (`$$…$$`), `\(…\)` and `\[…\]` all work. Use `\$` for a literal dollar sign; ordinary prices such as "$5 and $10" are left alone.

Supported: superscripts and subscripts, fractions (simple ones become ½ ¾), roots, Greek letters, `\sum \int \prod \lim` with limits, relations and arrows, set and logic symbols, `\mathbb{R}`, accents like `\vec` and `\hat`, `\text{…}`, `\left…\right`, and matrices, `cases` and `aligned` laid out on one line. A command Meno does not know is shown as written, never dropped.

Your TeX is stored untouched, so exports and edits lose nothing. When **typing answers**, write them the way you would in a chat: `x^2`, `x²`, `1/2`, `sqrt(x)` and `pi r^2` all match their TeX forms (digits must match exactly). Generated questions are asked to use TeX for math too.

In the terminal this is Unicode approximation, not typesetting, so there is no stacked two-dimensional layout: a fraction reads `(a+b)/c`. The browser typesets real two-dimensional math, so the list above describes the terminal; KaTeX supports [a much larger set](https://katex.org/docs/supported.html) and shows an unsupported command in red rather than dropping it.
