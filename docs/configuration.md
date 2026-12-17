# Configuration

Settings live in `~/.config/meno/config.toml` (`meno paths` prints the real location) and in the settings screen (`s`).

## Connecting a model

The model is used for three things: writing new questions (and checking them), judging close answers, and explaining wrong ones. Anything that speaks the OpenAI chat API works. For [Ollama](https://ollama.com):

```sh
ollama pull qwen3.5:4b
```

Meno's defaults already point at `http://localhost:11434/v1` with `qwen3.5:4b`, a small model (about 3 GB, runs on most laptops, also on CPU only). It was checked against the larger `qwen3:8b` on 422 hand-labelled answers and generated questions: the two judge answers equally well, and `qwen3:8b` is a little better at rewording unclear questions and at tagging, so choose it if you have the memory (`ollama pull qwen3:8b`). Open the settings screen (`s`), adjust the server URL and model, and press `t` to test the connection; it lists the models the server offers.

- **Reasoning models** can spend their whole token budget thinking and return nothing. Meno sends `reasoning_effort: "none"` by default, which Ollama honours (and which makes calls several times faster). If your server rejects that field, set `llm.reasoning_effort` to an empty string.
- **API keys.** For a hosted endpoint, put the key in an environment variable and name it in `llm.api_key_env` (default `MENO_API_KEY`). A literal `llm.api_key` also works but is stored in the config file.
- **HTTPS** works against remote endpoints.
- **Quality.** The same model that writes a question also checks it, so the check catches obvious problems but not every subtle factual error. A larger model, or a different one, makes a better reviewer. On a very small deck a small model tends to paraphrase what you have, and the quality gate will correctly reject most of it.

## Notes and images

A deck made from notes needs the model to write its questions, so connect one first. Text notes (md, txt, PDF, docx, HTML, EPUB) need nothing more. Scanned pages and images are read by [OCR](#ocr) first, and by a vision model only where OCR cannot read them.

### Vision model

A **vision model** reads what OCR cannot: photos, diagrams, handwriting, and badly scanned pages. The usual text models cannot read pictures. Set `llm.vision_model` to a model your server offers that accepts images (with Ollama, for instance, `ollama pull llava` or another multimodal model). It uses the same `llm.base_url` and API key as the main model. Scanned PDFs use the same model, one call per page (see [Using Meno](usage.md#making-a-deck-from-your-notes)). Vision requests get at least 8,192 reply tokens and a 10-minute timeout whatever the main model uses, because a page of text is a long reply and vision models are slow; an empty reply is retried once. Pictures are shrunk to 1,800 pixels on the long side and rotated upright before they are sent, and up to three files are read at the same time; a server that handles one request at a time simply queues them. A file that is not really an image is refused before the model is asked. If `vision_model` is empty, adding an image fails with a message naming the setting; there is no fallback to OCR and nothing is sent anywhere else. The text the model reads is shown to you to keep or drop before it is saved.

`qwen3.5:4b` also reads images, so setting `llm.vision_model = "qwen3.5:4b"` needs no second model (it read a 22-page scan in about two minutes at 98% word recall, against about twelve for `qwen3-vl:8b`).

For speed with Ollama: choose an **Instruct** vision model (for example `ollama pull qwen3-vl:8b-instruct`) rather than the default `qwen3-vl:8b`, which is a *thinking* model that spends tokens reasoning before it answers; and know that Ollama serves one request at a time unless you start it with `OLLAMA_NUM_PARALLEL` above 1, which is why `llm.vision_parallel` defaults to 1. Raise both together if you have the memory.

If the model's context is small, long notes work better in smaller pieces: Meno already sends only a few chunks of about 1,500 characters per request, so this is rarely needed.

## OCR

Scanned PDF pages and image notes are read with [Tesseract](https://github.com/tesseract-ocr/tesseract), run as a separate program, so nothing is sent anywhere and a page takes under a second. Pages are read at once, one per core, which is why the 22-page scanned textbook in `examples/notes` takes about a second on a 12-core machine, with over 99% of its words right.

Before a page is read, its ruled lines are erased: blanks to write in, table rules and underlines (any dark horizontal stroke many times longer than it is thick, so letters are never touched). Tesseract otherwise reads them as part of the words beside them ("la ventana" becomes "laventana"). The page is then read as one block of text, line by line across the page, so a table row (a word and its translation) stays on one line. A page laid out in two columns of running text is read across both columns; this suits notes and textbooks, which are one column with tables in it.

- **Installing.** The Nix packages and the Docker image include Tesseract with English, Spanish, French, German, Portuguese and Italian, so those only need choosing in the settings (the language list there shows what is installed). The setting chooses languages; it cannot download them, because Meno talks only to your model server. For anything else install it yourself: your package manager's `tesseract-ocr` plus a language package (`tesseract-ocr-<code>` on Debian and Ubuntu); or with Nix `meno.lib.mkMenoWith pkgs { ocrLanguages = [ "eng" "jpn" ]; }`, used as the `package` of the Home Manager or NixOS module. If a language is missing, the error lists the ones that are installed.
- **Which language data.** The Nix packages and the Docker image use Tesseract's *fast* language data ([tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast), which is also what Debian and Ubuntu install). On the example textbook it was both faster and more accurate than the larger standard and "best" data: 99.4% of words right in 1.0 s, against 99.1% in 1.5 s with the standard data and 99.1% in 2.3 s with the best. To use other data, point `TESSDATA_PREFIX` at a folder of `.traineddata` files.
- **Languages.** Choose them in the settings (`s` in the terminal app, the Settings page in `meno web`): *OCR languages* is a list of the languages Tesseract has installed, by name ("Spanish", not `spa`), and you tick the ones your notes are written in. Pick at least one; for a Spanish textbook written in English, tick both. They must match the notes: the wrong language gives wrong letters, and English alone reads Spanish accents badly (93% of words right on the example textbook, against 99.6% with Spanish). English is always put last in what is saved, because Tesseract favours the first language when two readings compete and English data cannot write an accent, so with English first some `í` and `ñ` came out as `i` and `fi` (`spa+eng` reads them right, `eng+spa` does not). A language you chose that is no longer installed stays in the list marked "not installed", so you can untick it. If the list cannot be shown (Tesseract is missing, or *OCR program* is empty) the settings say why and keep what is set.

  The config file stores them as Tesseract writes them, `ocr.languages = "spa+eng"`; commas or spaces (`eng,spa`) are read too.
- **Which pages go to the vision model.** A page whose mean word confidence is under `ocr.min_confidence`, or with a lot of very doubtful words, or with almost no text on a page full of ink, is "unsure". With a vision model set, the least confident unsure pages (at most `ocr.vision_pages`, default 4, per file) are read by it, and the rest keep their OCR text with a warning. With none set, all keep their OCR text with a warning. A blank page is skipped.
- **Turning it off.** Set `ocr.command` to empty and every scanned page goes to the vision model.
- **Seeing where the time goes.** `MENO_TRACE_INGEST=1 meno notes add ...` prints the time of each stage to stderr.

## What the settings screen shows

The settings screen (and the web *Settings* page) shows only the few things people change: the server, model, API key, the model for images and scans, the languages in your notes, how many questions to write at first, and the endless pause (in seconds). A change takes effect and is saved as soon as you make it. If your config file is managed by Nix, the change lasts for the session and Meno says so.

Everything else is a tuning knob and lives in the config file only (see the reference below): temperature, token budget, timeout, reasoning effort, the quality bar, the duplicate threshold, retention, new cards per deck, text-recognition tuning. Edit the file (`meno paths` prints where it is) and restart. How hard new questions are, and which kinds, is chosen per deck on the deck screen, not here.

## Settings reference

| Key | Default | Meaning |
|---|---|---|
| `llm.base_url` | `http://localhost:11434/v1` | OpenAI-compatible base URL |
| `llm.model` | `qwen3.5:4b` | Model id as the server lists it |
| `llm.vision_model` | empty | Vision model for reading images added as notes; empty means images cannot be added |
| `llm.vision_parallel` | `1` | Vision requests at once; raise only if the server runs requests in parallel (`OLLAMA_NUM_PARALLEL`) |
| `ocr.command` | `tesseract` | The Tesseract program; empty turns OCR off |
| `ocr.languages` | `eng` | Tesseract language codes joined with `+` (commas work too), e.g. `spa+eng`; chosen by ticking names in the settings, which stores English last |
| `ocr.min_confidence` | `70` | A page read with less confidence (0-100) is "unsure" and may go to the vision model |
| `ocr.vision_pages` | `4` | Most pages of one file sent to the vision model; the rest keep their OCR text |
| `ocr.workers` | `0` | Pages read at once; `0` means one per core |
| `llm.api_key_env` | `MENO_API_KEY` | Environment variable holding the API key |
| `llm.api_key` | empty | A literal key; leave empty for local servers |
| `llm.temperature` | `0.7` | |
| `llm.max_tokens` | `4096` | Reply budget |
| `llm.reasoning_effort` | `none` | Sent as `reasoning_effort`; empty omits it |
| `llm.timeout_secs` | `120` | Per request |
| `generation.count` | `5` | Questions asked for per request while studying and on "write questions"; `0` turns automatic writing off |
| `generation.first_batch` | `20` | Questions written when a deck is first made from notes |
| `generation.min_score` | `4` | Verifier score (1-5) required on every criterion |
| `generation.duplicate_threshold` | `0.8` | Text similarity at which a candidate is dropped before verification |
| `study.retention` | `0.9` | Target probability of recall at review time; higher means more frequent reviews |
| `study.new_per_deck` | `10` | New cards introduced per flashcard session |
| `study.interleave` | `true` | Mix decks in flashcard sessions |
| `study.endless_auto_advance_ms` | `0` | Pause before a correct endless answer moves on; `0` waits for `Enter` |
| `study.generate_in_endless` | `true` | Write new questions during an endless session; `false` studies only the deck as it is |
| `study.second_look` | `true` | Also ask the model about a typed answer that looks plainly wrong, in case it only differs in wording (one extra model call per wrong answer) |
| `study.explain_correct` | `true` | Also write why a right answer is right, not only what was wrong (one extra model call per answer) |
| `study.export_dir` | empty | The folder the export browser opens in; empty means your Downloads folder (or home) |

## Nix modules

The flake exposes `packages`, a dev shell, an overlay (`overlays.default`), and runs the test suite in the sandbox as part of `nix flake check`.

**Home Manager** (`homeModules.default`):

```nix
{
  inputs.meno.url = "github:kingAJK30/meno";
  # ...
  imports = [ inputs.meno.homeModules.default ];

  programs.meno = {
    enable = true;
    settings = {
      llm = { base_url = "http://localhost:11434/v1"; model = "qwen3.5:4b"; };
      generation.count = 5;
    };
  };
}
```

`settings` is written to `~/.config/meno/config.toml`, which then belongs to Nix and is read-only. Meno notices: the in-app settings screen applies your changes for the current session and tells you they will not persist. Keep API keys out of `settings` (the Nix store is world-readable); set `llm.api_key_env` and export that variable instead.

**NixOS** (`nixosModules.default`): `programs.meno.enable = true;` puts the package on the system path. Per-user settings are better managed with the Home Manager module.

**Web service** (`nixosModules.meno-web`): runs `meno web` under systemd with its own state directory.

```nix
services.meno-web = {
  enable = true;
  address = "0.0.0.0";                          # anything but loopback needs a token
  environmentFile = "/run/secrets/meno-web";    # a file containing MENO_WEB_TOKEN=...
  openFirewall = false;                         # put a TLS proxy in front instead
  settings.llm = { base_url = "http://localhost:11434/v1"; model = "qwen3.5:4b"; };
};
```

`settings` is written to a read-only config file, so the settings page applies changes until the service restarts. Keep the token and any API key in `environmentFile`, not in `settings`.
