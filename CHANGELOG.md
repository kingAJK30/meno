# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

### Added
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

### Changed
- `meno export` and the export keys write `.meno` files. The text deck format and CSV/TSV are now import-only, and importing a name that already exists asks instead of failing.
- Generation requests share one implementation in `meno-core` (the two front-ends each had a copy).
- Uploads to `meno-web` for notes and deck files may be up to 64 MB.
- The workspace is split into `meno-core`, `meno-tui` and `meno-web`; the study session lives in core.
