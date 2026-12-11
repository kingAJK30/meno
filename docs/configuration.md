# Configuration

Settings live in `~/.config/meno/config.toml` (`meno paths` prints the real location) and in the settings screen (`s`).

## Connecting a model

The model is used for three things: writing new questions (and checking them), judging close answers, and explaining wrong ones. Anything that speaks the OpenAI chat API works. For [Ollama](https://ollama.com):

```sh
ollama pull qwen3:8b
```

Meno's defaults already point at `http://localhost:11434/v1` with `qwen3:8b`, which is the model it has been developed and tested against. Open the settings screen (`s`), adjust the server URL and model, and press `t` to test the connection; it lists the models the server offers.

- **Reasoning models** can spend their whole token budget thinking and return nothing. Meno sends `reasoning_effort: "none"` by default, which Ollama honours (and which makes calls several times faster). If your server rejects that field, set `llm.reasoning_effort` to an empty string.
- **API keys.** For a hosted endpoint, put the key in an environment variable and name it in `llm.api_key_env` (default `MENO_API_KEY`). A literal `llm.api_key` also works but is stored in the config file.
- **HTTPS** works against remote endpoints.
- **Quality.** The same model that writes a question also checks it, so the check catches obvious problems but not every subtle factual error. A larger model, or a different one, makes a better reviewer. On a very small deck a small model tends to paraphrase what you have, and the quality gate will correctly reject most of it.

## Settings reference

| Key | Default | Meaning |
|---|---|---|
| `llm.base_url` | `http://localhost:11434/v1` | OpenAI-compatible base URL |
| `llm.model` | `qwen3:8b` | Model id as the server lists it |
| `llm.api_key_env` | `MENO_API_KEY` | Environment variable holding the API key |
| `llm.api_key` | empty | A literal key; leave empty for local servers |
| `llm.temperature` | `0.7` | |
| `llm.max_tokens` | `4096` | Reply budget |
| `llm.reasoning_effort` | `none` | Sent as `reasoning_effort`; empty omits it |
| `llm.timeout_secs` | `120` | Per request |
| `generation.count` | `5` | Questions generated per request; `0` turns generation off |
| `generation.min_score` | `4` | Verifier score (1-5) required on every criterion |
| `generation.duplicate_threshold` | `0.8` | Text similarity at which a candidate is dropped before verification |
| `study.retention` | `0.9` | Target probability of recall at review time; higher means more frequent reviews |
| `study.new_per_deck` | `10` | New cards introduced per flashcard session |
| `study.interleave` | `true` | Mix decks in flashcard sessions |
| `study.test_length` | `20` | Questions per test |
| `study.ask_confidence` | `true` | Ask "how sure are you?" in tests |
| `study.endless_auto_advance_ms` | `700` | Pause before a correct endless answer moves on; `0` waits for `Enter` |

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
      llm = { base_url = "http://localhost:11434/v1"; model = "qwen3:8b"; };
      generation.count = 5;
    };
  };
}
```

`settings` is written to `~/.config/meno/config.toml`, which then belongs to Nix and is read-only. Meno notices: the in-app settings screen applies your changes for the current session and tells you they will not persist. Keep API keys out of `settings` (the Nix store is world-readable); set `llm.api_key_env` and export that variable instead.

**NixOS** (`nixosModules.default`): `programs.meno.enable = true;` puts the package on the system path. Per-user settings are better managed with the Home Manager module.

**Web service** (`nixosModules.meno-web`): runs `meno-web` under systemd with its own state directory.

```nix
services.meno-web = {
  enable = true;
  address = "0.0.0.0";                          # anything but loopback needs a token
  environmentFile = "/run/secrets/meno-web";    # a file containing MENO_WEB_TOKEN=...
  openFirewall = false;                         # put a TLS proxy in front instead
  settings.llm = { base_url = "http://localhost:11434/v1"; model = "qwen3:8b"; };
};
```

`settings` is written to a read-only config file, so the settings page applies changes until the service restarts. Keep the token and any API key in `environmentFile`, not in `settings`.
