# Using Meno

All three study modes record into the same memory: a question's schedule does not care which mode you answered it in. Press `?` in the library or a deck for in-app help.

## Making a deck from your notes

The main way to make a deck is to give Meno your notes and let the model write the questions.

1. In the library press `N` (or run `meno new "Deck name" FILE…`, or use the *New deck from your notes* form in `meno web`).
2. Name the deck, then choose your notes in the file picker. In the terminal picker `Enter` adds a file and `Ctrl-D` adds a whole folder (the highlighted one, or the one you are in); the command line accepts files and folders, and the web form accepts several files at once.
3. Meno reads the files, stores their text, and the model writes the first batch of questions in the background (20 by default; the *First batch* setting). They pass the same quality gate as any generated question, with one extra rule: a question must be answerable from your notes, and its answer stated in them.

Supported notes: Markdown and plain text (`.md`, `.txt`), PDF, Word (`.docx`), HTML, EPUB, and images (`.png`, `.jpg`). A PDF with a text layer is read directly.

**Scanned pages and pictures are read by OCR first.** A scanned PDF (pages that are pictures of text) or an image note goes to [Tesseract](https://github.com/tesseract-ocr/tesseract), which reads a page in under a second, a page per core at once: the 22-page scanned textbook in `examples/notes` takes about a second, with over 99% of its words right, where a vision model needs ten minutes or more. Ruled lines (blanks to fill in, table rules) are erased first, so the words beside them are not glued together, and each table row is read across, so a word stays next to its translation. Only a page Tesseract is unsure about (little text, or low confidence: a photo, a diagram, a poor scan) goes to the vision model, if you set one, and at most 4 pages of one file do, least confident first. The rest keep their OCR text and the result tells you which pages are doubtful. A PDF that mixes real text and scans uses the text where it exists.

Tesseract has to be installed with the language data of your notes (the Nix packages and the Docker image bring English, Spanish, French, German, Portuguese and Italian; see [configuration](configuration.md#ocr)). In the settings (`s`) open *OCR languages* and tick the languages your notes are written in (for example Spanish and English for a Spanish textbook): the list shows the languages Tesseract has installed, by name. The default is English only, and reading Spanish with English data garbles accents. Without Tesseract, scanned pages go to the vision model one by one as before, which works but is slow, and Meno says so. Text that OCR read is saved as it is; only text a vision model wrote is shown for you to keep or drop.

Scanned pages take the picture out of the PDF (JPEG, or uncompressed or Flate pixels; JBIG2, CCITT, JPEG 2000 and palette pictures are named in an error) and turn it upright by the page's rotation. Pictures sent to a vision model are first turned upright (EXIF) and shrunk to 1,800 pixels on the long side. Everything goes only to the server you configured, and OCR never leaves your machine.

Only the extracted text is kept, not the original file. Long notes are split into chunks, and each round of generation draws on the chunks it has used least, so a long set of notes is covered rather than one corner of it. A question remembers which note it was written from; deleting the note keeps the question.

On a deck that has notes, **every** kind of generation uses them: `g` on the deck and endless sessions. Add notes to any deck (including an imported one) with `a`, or use `meno notes add/list/remove`. Adding a file with the same name as an existing note replaces it.

**Questions and notes side by side.** The deck screen has two halves: the questions on the left, the notes on the right (name, size and how many chunks). `Tab`, `→` or `o` move the cursor to the notes; `Tab`, `←` or `h` bring it back. In the notes half `↑↓` select and `d` deletes a note (after asking; its questions are kept). In `meno web` the deck page has a **Questions** tab and a **Notes** tab: the Notes tab has the upload form, which takes several files at once (hold Ctrl or Shift in the file window), and the list of notes with a delete button for each.

**Write questions** (`g` on the deck; *Write questions* under *More options* in `meno web`) is one control with two choices. *Add more* writes questions beside the ones you have. *Replace them all* throws away the deck's questions and writes a fresh set from all its notes, as many as *First batch* (20 by default). It says first how many questions it will replace and asks you to confirm, because their study history goes with them. The new questions are written first and the old ones are removed only when they arrive, so if the model is down, or the quality gate rejects every new question, nothing changes. Replacing needs notes: a deck without any is refused with a message.

The model quality matters most here. A small local model writes plainer questions than a large one, and it will reject many of its own candidates on short notes; give it more material, or a bigger model.

## Editing a question

In a deck, `Enter` on a question (the *edit* link in `meno web`) opens it in the same text format as a deck file: `Q:` and `A:` lines, `Why:` (optional, for decks you write by hand), `Tags:`, `{{blanks}}` for fill-in, `- [x]` for the right option. Changing the answer resets that question's schedule; changing only the wording keeps it. `+` adds a new question the same way.

## Study modes

### Flashcards

Shows the questions that are due, then new ones (default 10 per deck per session). Think of the answer, reveal it with `Space`, and rate your recall: `1` Again, `2` Hard, `3` Good, `4` Easy. `F` in the library interleaves all your decks in one session.

### Endless

**Study is Endless.** `Enter` on a deck in the library (the *Study* button in `meno web`) starts it; Flashcards are under the deck screen (*More options* in `meno web`). There is no length and no confirmation between questions:

- Your questions come first (due, then new, then the rest), mixed with generated ones as they arrive. When you have been through everything, the deck goes round again.
- A question you miss returns after four others, up to three more times, until you get it right.
- New questions are written in the background, aimed at your recent misses, and kept ahead of you. If the model is unavailable you carry on with your own questions.
- A correct answer waits for `Enter` like a wrong one (set `study.endless_auto_advance_ms` for a pause that moves on by itself).
- **Why.** After every answer the model says why: when you are wrong it reads *your* answer and says what the mistake was, and when you are right it says the idea behind the answer ("Why"; `study.explain_correct = false` skips the right-answer ones), using the passage of your notes the question came from. Nothing written in advance is shown, so the explanation answers what you actually said.
- **Source.** A question written from your notes shows the note it came from and the sentence in it that matches best, so you can check a doubtful question against your own material.
- **Fix it on the spot.** `e` edits the question you just saw and `d` deletes it (press twice). Nothing is recorded for a question you delete.
- **Choose what is written, per deck.** On the deck screen, before you start (`m` in the terminal; the *New questions* box on the deck page in `meno web`), tick how hard the new questions should be (easy recalls a fact, medium asks why, hard applies and compares; tick several to mix them, or none to match the deck) and which kinds to write (short answer, fill in the blank, multiple choice). Each deck keeps its own choice, it travels in the `.meno` file, and it steers every batch of new questions for that deck, including the ones written while you study. Questions already in the deck are not changed. To change it, leave the session and set it again.

`Esc` ends it. You are scored on **improvement**: the share of questions you got wrong that you later got right. You also see what you learned, how many weak spots you strengthened, your best streak, and a list of what is still unsolved.

## Keys

| Where | Keys |
|---|---|
| Library | `Enter` study (Endless) · `o` open the deck · `N` new deck (from notes, or from a deck file) · `F` flashcards for every deck · `S` stats · `s` settings · `D` delete deck · `?` help · `q` quit |
| Deck | `n` study · `m` question style (how hard, which kinds, and the rules from critiques; `x` removes a rule) · `a` add notes · `f` flashcards · `g` write questions (add more, or replace them all) · `t` new questions on or off for this deck · `e` export (a backup, a copy to share, or for Anki; a folder browser opens first) · `Tab` switch between the left half and the notes · `D` delete deck · `?` help · `Esc` back |
| Deck, categories | `c` new category · `r` or `Enter` rename (a name that exists merges the two) · `d` delete (and say where its questions go) · `T` let the model group more than 15 narrow topics into 10 to 15 broad ones · `P` find categories for everything in your notes (adds the missing ones) · `R` file the questions under the categories again · `l` the list of every question |
| Deck, questions | `Enter` edit the selected question · `+` add a question (in the editor `Ctrl-S` saves, `Esc` cancels; same format as a deck file) · `d` delete a question · `Esc` back to the categories |
| Deck, notes | `d` delete the note (its questions are kept) |
| Flashcards | `Space` reveal · `1` Again · `2` Hard · `3` Good · `4` Easy · `e` edit · `d` delete (press twice) · `?` help |
| Endless | `Enter` submit · `Ctrl-G` I don't know · then `Enter` next · `y`/`n` overrule the mark · `e` edit the question (`Ctrl-S` saves) · `d` delete it (press twice) · `u` the question is unclear · `c` critique it (it is removed, and your note becomes a rule for the deck) · `f` ask about the explanation · `?` help · `Esc` end and see your score |
| File picker | `↑↓` move · `Enter` open or choose · `Space` tick a note, to add several at once (notes only; `Enter` then adds them all) · `Ctrl-D` add the whole folder (notes), or save the export in this folder (export) · `←` or `Backspace` parent folder · type to filter · `Tab` show all files · `Ctrl-H` hidden files · `~` home · `Esc` cancel |
| Settings | `↑↓` select (sections are grouped) · `Enter` change a setting (it takes effect and is saved at once) · OCR languages: `↑↓` move · `Space` tick · `Enter` done · `t` test connection · `Esc` back |

In endless mode, keys do nothing during the pause after a correct answer, and `Enter` on an empty answer is ignored, so a habitual second `Enter` can never answer the next question with nothing.

Generated questions are not labelled in the interface, so edit (`e`) or delete (`d`) any that turn out to be wrong. The footer at the bottom of each screen shows only the few keys you reach for first, and `?` lists the rest.

## How answers are graded

Typed answers are compared after ignoring case, punctuation and leading articles, and small typos in longer words are forgiven. Numbers must match exactly, so `1951` is not a typo for `1950`. If an answer is close but not clearly right (it adds extra words, say), the model is asked to judge it; if no model is reachable, you are asked to mark it yourself. You can overrule any mark with `y`/`n`.

## Stats

Press `S` in the library for your streak, per-deck progress and accuracy, accuracy by question type, the questions you miss most (the ones to work on), reviews per day and a due-date forecast. Reviews per day count every answer: endless and flashcards.

## Backups, and when something goes wrong

Your decks, notes and progress live in one SQLite file (`meno paths` prints where). Meno keeps a copy of it next to it, `meno.db.bak`, refreshed at most once a day and only once there is something in the library. It is taken with SQLite's own consistent copy, so it is safe even while the app is running. For a copy you control, export a deck (`e` on the deck): a `.meno` file holds the questions, notes and progress.

- **"is damaged, or is not a Meno library".** Meno checks the file when it starts and refuses a damaged one without changing it. Close Meno, move the damaged file aside and copy `meno.db.bak` to the original name (or import a `.meno` export into a fresh library).
- **"made by a newer Meno".** The library was written by a newer version. Update Meno; an older one will not open it rather than misread it.
- **"in use by another program".** Another Meno (or `meno web`) holds the file. The terminal app and `meno web` can run at the same time and wait for each other briefly, so this is rare.
- **"disk is full" / "can't write".** The thing you were doing was not saved, and nothing saved before is affected. A question you were answering is not recorded until it can be. Free some space and try again; if you were rebuilding a deck's questions, the old ones are kept unless every new one was saved.
- **A crash or power cut** in the middle of writing leaves the library as it was at the last completed save. A deck being rebuilt keeps its old questions until the new ones are stored.
- **"has a mistake in it" (settings file).** The message names the file and the line. Meno never rewrites a settings file it cannot read, so fix the line by hand, or move the file away to start again with the defaults.
- **No model.** Everything that does not need one still works: import a deck file (`N`, then *from a deck file*), flashcards, and studying with typed answers (close answers are marked by spelling alone, and you can overrule any mark). Writing questions, explanations of a wrong answer and judging a borderline answer wait for a model; Meno says so in a sentence instead of an error.

## Command line

```text
meno [--config FILE] [--db FILE] [COMMAND]

meno                          open the TUI
meno new NAME FILE…           make a deck from notes (files or folders); the model writes the questions
         [-n COUNT]              how many (default: the First batch setting)
meno notes add DECK FILE…     add notes to a deck
meno notes list DECK          list a deck's notes
meno notes remove DECK NAME   remove a note (its questions are kept)
meno generate DECK [-n N]     write more questions, from the notes if there are any
meno import FILE [--name N] [--replace | --new]
                              import a .meno file, or an older .txt/.csv/.tsv deck
meno export DECK [-o FILE] [--no-progress | --anki]
                              write a .meno file (with your progress unless --no-progress),
                              or an Anki text file
meno list                     list decks
meno paths                    print the config and database locations
meno uninstall [--purge] [-y] remove Meno: it lists what goes and asks first; your decks and
                              settings stay unless --purge (a brew, scoop or nix install is
                              pointed at its own uninstall command instead)
```

`--config` and `--db` work with every command, which makes it easy to keep separate collections. By default your data lives in `~/.local/share/meno/meno.db` and your settings in `~/.config/meno/config.toml`; `meno paths` prints the real locations.

## Web mode

`meno web` serves the same library, scheduling and study modes in a browser. It uses the same database and config as the terminal app, so reviews made in either show up in both.

```text
meno web [--bind ADDR] [--no-open] [--config FILE] [--db FILE] [--token TOKEN]

meno web                          serve and open http://127.0.0.1:7878
meno web --bind 127.0.0.1:9000    another port
meno web --no-open                do not open the page in your browser
```

The pages mirror the terminal screens: the library (make a deck from notes, import a `.meno` file or paste deck text), a deck (study it, add, edit or delete questions, add or delete notes, write questions, export), the flashcard and endless sessions, results, stats and settings. The look follows the terminal app: monospace, boxed panels and bracketed buttons, with keys `1`–`4` for choices and ratings and `g`, `s`, `,` for Library, Stats and Settings. Pages are plain HTML that works without JavaScript apart from live updates (a model's verdict arriving, endless auto-advance) and typeset math, which use bundled copies of htmx and [KaTeX](https://katex.org), so nothing is loaded from the internet. Without JavaScript, math shows as its TeX source.

### Self-hosting

By default the server listens on loopback only, and refuses requests whose `Host` is not `localhost`, `127.0.0.1` or `::1`. Listening on anything else requires an access token, and `meno web` will not start without one:

```sh
export MENO_WEB_TOKEN=a-long-random-string   # 8+ characters of letters, digits and -._~+/=
meno web --bind 0.0.0.0:7878
```

Visitors sign in once with the token (a `HttpOnly`, `SameSite=Strict` cookie); scripts can send `Authorization: Bearer <token>`. Prefer the environment variable to `--token`, since command lines are visible to other users. Every state-changing request must come from the page's own origin, pasted text is capped at 4 MB and uploads (notes, deck files) at 64 MB, ten wrong tokens in a minute lock the server for the rest of that minute, and the settings page never shows your API key. Pages are sent with a strict Content-Security-Policy (no inline scripts). See [SECURITY.md](../SECURITY.md) for what is and is not defended against.

The token travels in a cookie and the server speaks plain HTTP, so put a TLS-terminating reverse proxy in front of it before exposing it beyond a trusted network, and have the proxy send `X-Forwarded-Proto: https` so the cookie is marked `Secure` (Caddy and most nginx setups do this when asked). With Caddy:

```text
meno.example.com {
    reverse_proxy 127.0.0.1:7878
}
```

With nginx, proxy to the same address and pass `Host` through (`proxy_set_header Host $host;`).

It is a single-user app: everyone who has the token shares one library.

**Docker.** The image keeps its library and settings in the `/data` volume:

```sh
docker build -t meno .
docker run -d -p 7878:7878 -v meno-data:/data -e MENO_WEB_TOKEN=change-me-please meno
```

**Nix.** `nix run github:kingAJK30/meno#web` tries it; `nixosModules.meno-web` runs `meno web` as a service (`services.meno-web`, see [configuration](configuration.md#nix-modules)).

### Notes on the web

*New deck from your notes* takes several files at once. Image notes are shown on a page of their own so you can keep the ones the vision model read correctly. A deck page lists its notes, and takes more. Reading a PDF, or an image through a vision model, happens while the page loads, so a large upload takes a moment. Importing a `.meno` file whose deck name is taken asks whether to replace the old deck or import beside it.
