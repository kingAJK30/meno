# Security

## Reporting a vulnerability

Please report security problems privately through [GitHub's private vulnerability reporting](https://github.com/kingAJK30/meno/security/advisories/new) rather than a public issue. Include steps to reproduce and the version or commit. You can expect a first reply within a week.

## Running `meno-web`

`meno-web` listens on loopback only by default and refuses requests with an unexpected `Host`. Listening on any other address requires an access token (`MENO_WEB_TOKEN`), and the server will not start without one. It does not terminate TLS: when exposing it beyond your machine, put it behind a TLS-terminating reverse proxy. See [Web mode](docs/usage.md#web-mode).

### What the web server defends against

- **Guessing the token.** After ten wrong tokens in a minute every request (the right token included) is refused with `429` until the minute is up. The comparison itself does not stop at the first wrong character.
- **Another site driving your session.** The session cookie is `HttpOnly` and `SameSite=Strict`, every state-changing request must carry the page's own `Origin` (or, from a browser that sends none, `Sec-Fetch-Site: same-origin`), and a loopback server with no token also checks `Host` against DNS rebinding.
- **Script injection.** Pages are sent with a `Content-Security-Policy` that allows scripts only from the server's own files (no inline script, no `eval`), forbids framing, `<base>` and form posts elsewhere. Everything a person typed or a model wrote is HTML-escaped; math is typeset in the browser from escaped text.
- **Cookie theft over the wire.** Behind a TLS proxy that sends `X-Forwarded-Proto: https`, the cookie is also marked `Secure`. Without TLS the token crosses the network in clear: do not expose `meno-web` without it.
- **Hostile files.** Uploads are capped (64 MB), a zip-based file (`.meno`, Word, EPUB) may not unpack to more than 200 to 256 MB in all, a picture may not claim more than 80 to 120 million pixels, and a PDF picture whose compressed data inflates far past what it declares is refused before it is unpacked. A reader that panics on a malformed file is contained: the work is reported as failed and the server keeps running.
- **Piling up work.** At most two batches of uploaded notes are read at once; more are refused.

### What it does not defend against

- **Memory.** There is no memory limit on the process. A hostile file inside the size limits can still make one request large. Treat the token as the line between trusted people and everyone else, and run the server in a container with a memory limit if that matters to you.
- **Several people.** It is a single-user app: everyone with the token shares one library and one set of settings, and a signed-in person can change the model server URL (and so see what is sent to it).
- **Weak tokens.** The token must be at least 8 characters; make it a long random string.

Dependencies are checked for known vulnerabilities on every push (`cargo audit`, including the SQLite that is built into the binary).

## Model servers

Meno sends deck text to the model server you configure. Use a local server if your decks are private.
