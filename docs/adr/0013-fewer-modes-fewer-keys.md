# 0013: Fewer modes, fewer keys, fewer settings

Status: accepted.

After ADR 0011 made Endless the way in, the app still carried three study modes, about eighteen deck keys, flagging beside deleting, twenty-four settings (fifteen behind "Advanced"), and a footer that listed most of them. This record is the audit that cut them back. Nothing here removes a capability a person was using to reach a goal; each cut either had a second route or was a tuning knob.

## Removed

- **Test mode.** Endless covers "ask me things and tell me how I did", and the stats screen now covers "how am I doing". Test brought with it a confidence prompt, a tag filter, a length setting, and a step that wrote questions after it ended; all went. `RunKind` is `Cards` or `Endless`; a fixed queue remains only for flashcards. Old reviews recorded as `test` stay in the history and in archives as plain text.
- **Flagging.** Flag hid a question but kept it, delete removed it; two routes to the same end. Edit and delete (twice) remain, in the deck and during a session. The `flagged` column stays in the database, unused, because dropping a column is not worth the migration; the upgrade sets it to 0 so nothing stays hidden by a flag that can no longer be undone. Archives still write `flagged: false` so an older Meno can read them, and ignore it on import.
- **Tags as something to look at.** Generated tags were noise, and the by-tag table is superseded by accuracy by question type and the questions you miss most. `Tags:` in hand-written decks is still read and kept.
- **Advanced settings.** The screen shows what a person changes (server, model, key, image model, OCR languages, first batch, endless pause). The rest are in the config file, which is the documented place for tuning. This also deleted the toggle and "advanced" machinery from the settings table and both front ends.
- **`Ctrl-F`.** It flagged-and-skipped while typing an answer. With flagging gone, `Ctrl-G` (I don't know) then `d` does the same job in two steps.

## Merged

- **Export** (`e`): one key that asks for a backup, a copy to share, or an Anki file, in place of `e`, `X` and `E`. The web deck page has one export control with the same three choices.
- **Write questions** (`g`): add more beside the existing ones, or replace them all from the notes, in place of `g` and `R`. On the web, one control with those two choices; replacing still asks first.
- **New deck** (`N`): from notes or from a deck file, in place of `N` and `i`.
- Two small menu choices share one `Menu` modal in the terminal app, so each is a table of lettered entries, not new UI.
- The library lost its own flashcards key; `F` (every deck) remains, and a single deck's flashcards are under its screen.

## Consequences

- An endless session now owns the answering flow alone, so the "empty Enter submits" policy and the confidence step are gone from the run; Enter on an empty answer is always ignored and `Ctrl-G` is the deliberate give-up.
- Removing flagging exposed that the database reuses the id of a deleted question, so a freshly generated question could inherit a deleted id and be hidden by the session's exclusion list. A stream now forgets what it knew about an id when a new question arrives under it.
- Existing `config.toml` files with `study.test_length` or `study.ask_confidence` keep loading; unknown keys are ignored.
