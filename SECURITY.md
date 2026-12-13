# Security

## Reporting a vulnerability

Please report security problems privately through [GitHub's private vulnerability reporting](https://github.com/kingAJK30/meno/security/advisories/new) rather than a public issue. Include steps to reproduce and the version or commit. You can expect a first reply within a week.

## Running `meno-web`

`meno-web` listens on loopback only by default and refuses requests with an unexpected `Host`. Listening on any other address requires an access token (`MENO_WEB_TOKEN`), and the server will not start without one. It does not terminate TLS: when exposing it beyond your machine, put it behind a TLS-terminating reverse proxy. See [Web mode](docs/usage.md#web-mode).

## Model servers

Meno sends deck text to the model server you configure. Use a local server if your decks are private.
