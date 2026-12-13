# 0007: TeX math is rendered as Unicode text

Status: accepted

A terminal cannot typeset, so `$…$`, `$$…$$`, `\(…\)` and `\[…\]` are converted to Unicode when displayed: `\frac{1}{2}` is ½, `x^2` is x², `\sqrt{x}` is √x, Greek letters, operators, arrows, `\mathbb{R}` and accents become their symbols. Anything with no Unicode form falls back to a readable one (`x^(n+1)`, `lim_(x → 0)`); unknown commands are shown as written rather than dropped.

- **The source is never changed.** Decks, the database, the deck-file export and the prompts sent to the model all keep TeX. Only display and grading convert (`meno_core::tex`).
- **Grading compares what a person would type.** Both sides go through a plain rendering, so `$x^2$` accepts `x^2`, `x²` and `x^{2}`, and `$\frac{1}{2}$` accepts `1/2`. Digits still have to match exactly.
- **Anki export** rewrites `$…$` to Anki's `\(…\)` and `$$…$$` to `\[…\]`, so Anki typesets it properly.
- **Generation** is told to write mathematics as TeX in dollar signs.
- **Ambiguity rule** for a lone `$` (as in "$5 and $10"): an opener must be followed by a non-space, a closer must follow a non-space and not precede a digit, and `\$` is a literal dollar.

Limits, accepted: no two-dimensional layout (fractions and matrices are inline: `(a+b)/c`, `(a b; c d)`), and no real glyph shaping. Images via a terminal graphics protocol would give true typesetting but are not portable, so they are left to a future front-end. The web front-end is that front-end: it leaves the TeX in place and typesets it with a vendored KaTeX (see [0009](0009-web-mode.md)). A cloze blank that itself contains `{{` inside TeX is not supported.
