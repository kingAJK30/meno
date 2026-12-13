# 0010: Decks are made from notes; the deck archive replaces the deck file

Status: accepted. Amends [0002](0002-db-canonical-text-interchange.md).

Until now a deck existed only after you wrote or imported its questions, and generation could only imitate questions you already had. That made the questions Meno wrote drift from your material and made the first step a chore. Now the main way to make a deck is to give Meno your notes and let the local model write the questions.

## Notes

- **Per-deck source material, stored as text.** A note is the extracted text of a file, with its filename and date added. The original is not copied: there is nothing to keep in sync, and nothing large in the database. Every format (md, txt, text-based PDF, docx, html, epub, and images) ends up as text.
- **Chunks.** Each note is split into chunks of about 1,500 characters at paragraph boundaries. A request samples the chunks it has used least (ties at random), so repeated requests cover all of the notes. A large request is spread over several groups of chunks, one model call each, so it is not packed into one prompt.
- **Notes feed every kind of generation.** The first batch, "generate now", post-test generation and endless sessions all draw on a deck's notes, when it has any. Notes can be added to any deck, including an imported one. Decks without notes behave as before.
- **Faithfulness.** With notes the prompt says the answer must be stated in the excerpt, and the verifier is shown the excerpt and fails an unsupported answer. The same model checks its own work (ADR 0005), so this narrows the problem and does not remove it.
- **Provenance.** An item carries a nullable link to the note it came from (set when all the chunks came from one note). Deleting a note clears the link and keeps the item.
- **Images use OCR first, then a vision model.** (The original decision, below, was vision only.)
- **Images (original decision).** The default text model cannot read pictures, so images go through an optional `llm.vision_model` on the same server and key. If it is unset, adding an image is a clear error. There is no OCR fallback. Because a model, not a parser, read the image, the text is shown to the user to keep or drop before it is saved. To keep that cheap, an image is decoded first (a file that is not an image is refused without a model call), turned upright by its EXIF orientation, and shrunk to at most 1,800 pixels on its longest side, in its own format (PNG stays PNG; JPEG is re-encoded at quality 85); an image that is already small and upright is sent byte for byte. A batch of files is read by up to three workers, results kept in order.
- **Scanned pages are read by OCR first, and a vision model only where OCR cannot.** The first version refused scanned PDFs, and the second read every scanned page with the vision model, which took 10 minutes for a 22-page book: an 8B model on a local GPU writes a page out at one request at a time, about 25 s of decoding a page, and no tuning of that gets under a minute. Tesseract (run as a child process, `ocr.rs`) reads the same book in about 4 s on all cores. Pages with pictures in a PDF are taken out as images (`pdf.rs`: JPEG decoded, uncompressed or Flate pixels rebuilt, rotation applied; JBIG2, CCITT, JPEG 2000 and palettes are named in an error). OCR's reading is kept when its mean confidence is at least `ocr.min_confidence` and few words are doubtful; a page with little text on a page full of ink (a photo or diagram) or low confidence is "unsure" and goes to the vision model, if set, up to `ocr.vision_pages` pages per file, least confident first, so the slow part is bounded. Blank pages are skipped. A mixed PDF uses its text layer where it has one. This reverses "no OCR fallback" above. OCR text is deterministic and is not shown for review; text a vision model wrote still is. Without Tesseract, scanned pages fall back to the vision model, with a warning saying how to get the fast path. The language is a setting (`ocr.languages`), English by default; the Nix packages and Docker image bundle six common languages, and the setting only selects among installed ones (Meno does not download language data: it talks only to the model server).
- **One function.** Reading, chunking and storing live in `meno-core` (`ingest`, `notes`); the terminal app, the web app and the command line all call them. In the terminal app reading runs as a background job; in the web app it runs while the request waits, which is simple and blocks the single user's other requests for a moment.
- **Limits.** Files over 50 MB are refused; web uploads are capped at 64 MB.

## The deck archive

The deck file (`# Deck:` / `Q:` / `A:`) carried questions only. With notes and review history that is no longer a whole deck, and ADR 0002's promise that files are interchange needs a format that can hold one. The **`.meno` archive** is that format:

- A zip with `manifest.json` (a `format` name, a `version`, the deck, its questions, and optionally each question's memory state and review history) and one text file per note. Zip is standard, inspectable and extends without breaking readers.
- **Export is a backup by default**: questions, notes and progress. **Export to share** leaves progress out (and with it the answers you typed).
- **Import creates a deck, atomically.** A name clash asks the user to replace the existing deck or import beside it as `Name (2)`. Decks are never merged: that would need stable item identities, which ADR 0002 deliberately avoids.
- **Versioning.** A file with a newer `version` is refused with a message; older files are always read. Chunks are not stored; they are rebuilt from the text on import.
- **The old formats become import-only.** The text deck format and CSV/TSV are still read (the examples keep working) but nothing writes them. Anki export stays as a separate one-way text export.

## Consequences

- ADR 0002 stands: SQLite is canonical, files are interchange. Its "deck files" are now archives, and the older format is read-only.
- A shared `.meno` file can contain copyrighted notes. The share option removes progress, not notes; that is the user's call.
- Because the archive is also the only lossless way to move a deck, a later change to the manifest needs a version bump and a reader for the old one.
