# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

(Release candidate: 0.9.0-rc.6, 2026-12-16.)

### Added
- **`meno uninstall`.** Lists what it will remove and asks first. Your decks and settings are kept unless you pass `--purge`; for a copy installed with brew, scoop or nix it prints that tool's own uninstall command instead. Ollama and Tesseract are left alone.
- **Categories.** A deck's mastery is kept under ten to fifteen broad categories that the model proposes when questions are first written from your notes, and every question goes under one. On the deck screen you can add, rename, merge and delete them (`c`, `r`, `d`), or have the model group a deck's many narrow topics into a few (`T`). The categories are chosen from excerpts spread over all of your notes, so a long document (a course description, a textbook) is covered from end to end;; `P` finds categories for anything the current ones miss. The first batch of questions is spread over the whole document as well. The deck screen now leads with them; the list of questions is one key away (`l`). Questions are chosen so every category gets its turn before the weakest is pressed again. See ADR 0016.
- **Critique a question** (`c` after an answer): a note such as "no date questions" becomes a standing rule for the deck, the question is removed and another is written under the rule. Rules are listed under `m`, where one can be removed.
- **The feedback screen shows how mastery moved**, per category (`Ohm's law 40% → 52%`).
- **Markdown and subscripts.** `**bold**`, `*italic*`, `code` and `-` lists in model text are shown as formatting, in the terminal and in the browser, and `x^2`, `H_2O` and `10^{-3}` written without dollar signs are set as scripts. Every prompt now carries the same rules for math and formatting.
- **Tick several notes** with Space in the file browser, for a new deck or to add to one. **Export** opens the folder browser, starting in your Downloads folder (or the new "Export folder" setting, `study.export_dir`), then asks for the file name.
- The help (`?`) shows only the keys of the screen you are on.
- **Mastery.** The model names the topics of the questions it writes; each answer moves how well you know those topics, counting new wording more than a repeat, a fast right answer more than a slow one, and "I don't know" worst. Deck screens and the stats show each topic with a bar, and new questions are written about the weakest first. See ADR 0015.
- **This is unclear** (`u`, or the button): the question is reworded in the background and costs you nothing. **Ask about the explanation** (`f`, or the box) asks the model a follow-up about why you were wrong.
- **New questions on or off per deck** (`t`, or the button on the deck page).
- How long you take and whether you read the explanation are recorded with each answer and decide how soon a similar question returns. A deck keeps the fact each question tests, so variants are known as such.

### Fixed
- A new deck's first questions appear group by group as they are written, a group the model is too slow for is asked again for half as many questions, and a run that cannot finish says "Added 12 of 20" instead of failing whole. Groups are smaller (four questions from two passages).
- **Ctrl-G works on multiple choice** as "I don't know": it is marked a miss and shows the right option.
- True/false and yes/no questions are no longer written (answering "true" could pass them by luck). The explainer no longer praises, and is told not to invent a mistake when an answer that matches the reference was marked wrong; the judge is told to accept the same fact in other words.
- The cursor in a setting you are typing now shows where the arrow keys put it.
- The install error no longer names a release candidate that may be out of date.
- `meno web` opens your browser by default (`--no-open` to stop it; `--open` is gone). The delete and "mark it yourself" messages no longer name keys that the browser version does not have. A PDF read by an image model goes straight into the notes list instead of waiting in the image review. The generate button is next to Study on the deck page, and a box of several chosen files lists their names.
- **Smaller models work better.** Small models (a 4B) often wrote JSON with a slip in it (`["type"…` for `{"type"…`, an options list never closed, an object closed before its last keys) and lost the question; Meno now mends these and reads the rest of the reply. The answer judge states the key fact of the reference first and is told to reject vague or partial answers (`a gas` for oxygen, `red` for `red and blue`), which small models used to accept. Whether a wrong mark was right after all is decided by that judge alone: the explainer only explains a mark that is already wrong, so a model that wrote "Your answer is correct…" in place of one word, or waved wrong answers through, can no longer undo a mark. New questions after a miss stay on the missed fact instead of drifting to other parts of the notes.
- A wrong mark can be corrected: a typed answer that looks wrong is put to the judge (`study.second_look`), and if it was right worded differently it is marked correct. Giving up is never marked correct.

### Changed
- **The default model is now `qwen3.5:4b`** (about 3 GB, down from `qwen3:8b` at about 5 GB), so Meno runs well on more machines. On 422 hand-labelled answers it judges as well as `qwen3:8b` (97.9% against 98.1%) and writes as many usable questions; `qwen3:8b` is still a little better at rewording and tagging. It also reads images, so one model can replace a separate vision model. The install scripts and docs now pull it. Existing settings files keep whatever model they name.
- **Why wrong is now just Why, and it is written for right answers too**: after a right answer the model says the idea behind it. `study.explain_correct = false` turns the right-answer ones off (they cost a model call each). If you change the mark, the explanation is rewritten for the new verdict.
- A typed answer that looks plainly wrong is also put to the model in case it only differs in wording (`study.second_look`, on by default). `.meno` files now carry facts, unclear marks, the per-deck switch, and with progress the answer signals and mastery.
- **Questions are asked differently.** New questions come first; a question answered right the first time is not asked again while anything else is left. A miss is followed by a new, similar question (written in the background with another wording and angle), and a short rote one (a term, date or formula) is also asked word for word again, once, later. Nothing, nor its wording, comes back within the last five questions unless the deck is too small. When nothing new is left, the questions you missed come back first. See ADR 0014.
- A correct answer waits for Enter by default (`study.endless_auto_advance_ms = 0`), and `study.generate_in_endless = false` studies only the deck as it is.
- The install scripts offer to install Ollama and Tesseract, and to download the default model (`--yes`, `--no-deps`; `-Yes`, `-NoDeps` on Windows).
- **`meno web` replaces the separate `meno-web` program.** The browser version is a subcommand of `meno`, so there is one program to install, update and remove. It takes the same options (`--bind`, `--no-open`, `--token`) and the global `--config` and `--db`. Releases, the install scripts, the Homebrew and Scoop packages and the Docker image carry only `meno`; the Nix `meno-web` package and `mkMenoWeb` are gone (use `meno`, or `nix run github:kingAJK30/meno#web`), and `services.meno-web` now runs `meno web`. An old `meno-web` left in your install folder can be deleted.

## 0.9.0 - 2026-12-12

The first public beta. Changes since the first commit:

### Added
- **One-line installs everywhere.** `install.sh` (Linux, macOS) and `install.ps1` (Windows) download the build for your machine, check its SHA-256 checksum, and install into your own folder without administrator rights. A Homebrew tap and a Scoop bucket are filled in from each stable release by the release workflow. Releases now carry builds for Linux x86_64 and arm64, macOS Apple Silicon and Intel, and Windows x86_64, with a `SHA256SUMS` file. A pre-release (`-rc`) is marked as one and never replaces `latest`.
- **Windows is supported.** The home folder, the browser opener and the line endings were the only things that assumed a unix system; Windows is now built and tested in CI beside Linux and macOS. `packaging/test.sh` runs both install scripts and the package templates against a pretend GitHub on every change, including the failures: a tampered download, a missing build, and an unknown release.
- **Why you were wrong, not a stored why.** A wrong answer is explained by the model from your own answer and, for a question written from your notes, the passage it came from. Generated questions no longer carry an explanation (the model is not asked for one), and a `Why:` stored with a question is not shown after an answer.
- **Source citations.** Feedback names the note a question was written from and the sentence in it that matches best (terminal and `meno-web`).
- **Edit and delete in the session.** `e` and `d` (twice) on the feedback screen and on a flashcard's back, and *Edit* and *Delete* buttons in `meno-web`. An edited question changes for the rest of the session; a deleted one leaves no review.
- **Difficulty and question types, per deck.** On the deck screen, before studying (`m`, or the *New questions* box in `meno-web`), choose how hard a deck's new questions are (easy, medium, hard, or a mix; none matches the deck) and which kinds are written (short answer, fill in the blank, multiple choice). Each deck keeps its own choice, it is saved in `.meno` files, and it steers all generation for that deck, endless included. A type that was not asked for is discarded even if the model writes it. Not a global setting.
- **Stats.** Accuracy by question type and the questions you miss most, in the terminal and in `meno-web`.
- **Decks from notes.** Make a deck by giving Meno your notes (md, txt, PDF, docx, HTML, EPUB, or images) and the local model writes the questions. `N` in the terminal app, a form in `meno-web`, and `meno new`. Notes can be added to any deck, and all generation (first batch, on request, after a test, endless) writes from them.
- Images are read by an optional vision model (`llm.vision_model`); you check the text before it is saved.
- Scanned PDFs and image notes are read with Tesseract first (about 1 s for the 22-page scanned textbook in `examples/notes`, a page per core, with over 99% of words right). Ruled lines (blanks, table rules, underlines) are erased before OCR, which keeps the words beside them apart, and each page is read line by line across, keeping table rows together. `ocr.languages` is chosen by ticking languages by name in the settings (a list of the ones Tesseract has installed; a pop-up in the terminal app, check boxes in `meno-web`), saved with English last, which reads accents better; the config file also takes commas as well as `+` (`eng,spa` used to turn OCR off, sending every page to the vision model). The Nix packages use Tesseract's fast language data, which was faster and more accurate than the standard data on that book. Only pages OCR is unsure about go to the vision model (at most 4 per file by default). New settings `ocr.command`, `ocr.languages`, `ocr.min_confidence`, `ocr.vision_pages`, `ocr.workers` and `llm.vision_parallel`. The Nix packages and the Docker image include Tesseract with English, Spanish, French, German, Portuguese and Italian; `mkMenoWith` takes `ocrLanguages`. A language that is not installed is reported with the list of those that are. `MENO_TRACE_INGEST=1` prints stage timings.
- Image notes are decoded, rotated upright and shrunk to 1,800 px before they are sent, and a batch of files is read three at a time.
- `meno notes add/list/remove`, `meno generate`, and `a` on a deck to add notes.
- **Questions and notes side by side.** The terminal deck screen shows the questions and the notes in two halves (`Tab` moves between them); `meno-web` gives the deck page a Questions tab and a Notes tab, the latter with a multi-file upload.
- **Regenerate** (`R`, or the button in `meno-web`): replaces a deck's questions with a fresh set written from all its notes. It confirms first, keeps flagged questions, and removes the old questions only once the new ones have arrived, so a failure changes nothing.
- **The `.meno` deck archive**: one file holding a deck, its notes and, optionally, your progress. Export (a backup) and export to share (`X`, `--no-progress`), and import with a replace-or-new choice when the name is taken.
- Settings `llm.vision_model` and `generation.first_batch`.
- `meno-web`: the study modes in a browser, with a terminal-style look and keyboard shortcuts.
- TeX math is typeset in the browser with a bundled KaTeX.
- Docker image and NixOS module for `meno-web`.

### Security and robustness
- **`meno-web` reads notes in the background.** An upload used to run the whole extraction while holding the server's one lock, so a slow scan or image model froze every other page. It now returns at once, the page shows "Working in the background…" and refreshes itself when the work is done, and image notes waiting for a check get a link. At most two batches are read at a time.
- **A job that panics no longer leaves a spinner running forever** (terminal and web). It is reported and dropped.
- **A Content-Security-Policy** with no inline script (confirmations moved into the bundled script), plus `Cross-Origin-Opener-Policy` and `Cross-Origin-Resource-Policy`.
- **Token guessing is throttled**: ten wrong tokens in a minute lock the server for that minute. The cookie is `Secure` behind an HTTPS proxy. A request that says it came from another site (`Sec-Fetch-Site`) is refused even without an `Origin`.
- **Session ids come from the operating system's randomness**, not the shuffling generator.
- **Hostile files**: zip-based files (`.meno`, Word, EPUB) have a total unpack budget, pictures have a pixel limit, and a PDF picture that inflates far past its declared size is refused before it is unpacked.
- **SQLite updated** (`rusqlite` 0.44, which bundles a SQLite that fixes RUSTSEC-2026-0459). Dependencies are now checked for vulnerabilities in CI.
- **Failure cases are handled and tested** (a damaged library, a full disk, a crash mid-write, two programs writing at once, a broken settings file, no model). Each now ends in a sentence that says what is wrong and what to do, and a damaged library is refused without being changed. The tests found and fixed three real problems: rebuilding a deck's questions deleted the old ones even when the new ones failed to save; two programs sharing the library failed at once with "database is locked" (writes now take the lock up front and wait up to five seconds); and nothing checked the file at start.
- **A daily backup copy** of the library (`meno.db.bak`), taken with SQLite's own consistent copy.
- **The first-run screen is accurate** (it still named a key that no longer imports) and says what works without a model; `meno list` on an empty library says how to make a deck.
- **The minimum Rust version is 1.89**, not 1.80 as stated before (dependencies already needed it).

### Fixed
- **A model that is not running is reported as unreachable, not slow.** The connection now has its own, shorter timeout (half the overall one, between 1 and 10 seconds), so a dead or unreachable server is given up on in seconds instead of after the full wait, and says "Can't reach your AI model". Found on Windows, where connecting to a closed port hangs instead of being refused at once.
- **A dead button in `meno-web`.** Endless sessions still showed "Flag as a bad question and skip" after flagging was removed; it did nothing. A test now checks that every button on a study page is something the session understands.
- Leftover wording from the removed Test mode in `--help`, the stats screen and comments.
- Dead code from the removed features (`test_items` and its tag filter, the include side of excluding a question, unused helpers) and an alias kept only for older tests.

### Removed
- **Test mode** and everything only it used: the confidence prompt ("how sure are you?"), `T` test by tag, the settings *Test length*, *Ask how sure you are* and *Questions per test*, and the questions written after a test. Studying is Endless or Flashcards. Old config files that still carry `study.test_length` or `study.ask_confidence` load fine; the keys are ignored.
- **Flagging a question** (`x`, `Ctrl-F`, and the flag buttons). Edit it or delete it instead; deleting asks twice. Questions that were flagged are brought back into use when the database is upgraded (nothing is deleted), so look through a deck you had flagged questions in.
- **Tags as a stat.** The model is no longer asked for tags, and the by-tag table is gone from stats. `Tags:` in hand-written decks is still read and kept.
- **The advanced settings.** The settings screen shows seven things; the tuning knobs (temperature, token budget, timeout, reasoning effort, quality bar, duplicate threshold, retention, new cards, interleaving, OCR internals) are config-file only and documented in `docs/configuration.md`.

### Changed
- **Fewer keys, same features.** `e` now asks what to export (a backup, a copy to share, or for Anki, replacing `X` and `E`); `g` asks whether to add more questions or replace them all (replacing `R`); `N` asks whether to start a deck from notes or from a deck file (replacing `i`); the library's own `f` is gone (open the deck, then `f`; `F` still reviews every deck). The web deck page has the same single *Write questions* and *Export* controls.
- Deleting the question that just came up no longer risks hiding the next question the model writes: ids are reused by the database, and an endless session now forgets a deleted question's id when a new question arrives under it.
- **A short footer.** Every screen's key line is now one line of the few keys you reach for first, ending in `? more` where there is more (for example `n study · m style · a add notes · Enter edit · ? more · Esc back`). Nothing was removed: the other keys still work and are listed in the help (`?`, which now also opens after you answer a question or on a flashcard). The file picker's extra keys (`Tab` all files, `Ctrl-H` hidden files, `~` home) are documented in the usage guide instead of the footer.
- A reply from the model that is not valid JSON as a whole (a missing comma, a stray brace, a reply cut off by the token limit) no longer loses every question in it: the well-formed ones are kept. With `qwen3:8b` this lost the whole batch in about 1 request in 8 at the default prompt and 1 in 2 when asking for hard questions.
- A cloze is asked to be one or two sentences, not a pasted paragraph.
- `meno export` and the export keys write `.meno` files. The text deck format and CSV/TSV are now import-only, and importing a name that already exists asks instead of failing.
- Generation requests share one implementation in `meno-core` (the two front-ends each had a copy).
- Uploads to `meno-web` for notes and deck files may be up to 64 MB.
- The workspace is split into `meno-core`, `meno-tui` and `meno-web`; the study session lives in core.
