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

## Web mode

`meno-web` serves the same library, scheduling and study modes in a browser. It uses the same database and config as the terminal app, so reviews made in either show up in both.

```text
meno-web [--bind ADDR] [--open] [--config FILE] [--db FILE] [--token TOKEN]

meno-web                          serve on http://127.0.0.1:7878
meno-web --bind 127.0.0.1:9000    another port
meno-web --open                   also open the page in your browser
```

The pages mirror the terminal screens: the library (import a file or paste deck text), a deck (study it in any mode, add, flag or delete questions, generate more, export), the test, flashcard and endless sessions, results, stats and settings. The look follows the terminal app: monospace, boxed panels and bracketed buttons, with keys `1`–`4` for choices and ratings and `g`, `s`, `,` for Library, Stats and Settings. Pages are plain HTML that works without JavaScript apart from live updates (a model's verdict arriving, endless auto-advance) and typeset math, which use bundled copies of htmx and [KaTeX](https://katex.org), so nothing is loaded from the internet. Without JavaScript, math shows as its TeX source.

### Self-hosting

By default the server listens on loopback only, and refuses requests whose `Host` is not `localhost`, `127.0.0.1` or `::1`. Listening on anything else requires an access token, and `meno-web` will not start without one:

```sh
export MENO_WEB_TOKEN=a-long-random-string   # 8+ characters of letters, digits and -._~+/=
meno-web --bind 0.0.0.0:7878
```

Visitors sign in once with the token (a `HttpOnly`, `SameSite=Strict` cookie); scripts can send `Authorization: Bearer <token>`. Prefer the environment variable to `--token`, since command lines are visible to other users. Every state-changing request must come from the page's own origin, uploads are capped at 4 MB, and the settings page never shows your API key.

The token travels in a cookie and the server speaks plain HTTP, so put a TLS-terminating reverse proxy in front of it before exposing it beyond a trusted network. With Caddy:

```text
meno.example.com {
    reverse_proxy 127.0.0.1:7878
}
```

With nginx, proxy to the same address and pass `Host` through (`proxy_set_header Host $host;`).

It is a single-user app: everyone who has the token shares one library.

**Docker.** The image keeps its library and settings in the `/data` volume:

```sh
docker build -t meno-web .
docker run -d -p 7878:7878 -v meno-data:/data -e MENO_WEB_TOKEN=change-me-please meno-web
```

**Nix.** `nix run github:kingAJK30/meno#web` tries it; `nixosModules.meno-web` runs it as a service (`services.meno-web`, see [configuration](configuration.md#nix-modules)).
