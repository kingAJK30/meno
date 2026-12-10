# 0003: NixOS support is first-class

Status: accepted

The repo ships a flake with a package, overlay, app, dev shell and checks. Dependencies must build in the Nix sandbox: SQLite is bundled and the HTTP client uses rustls, so there are no system libraries to wire up. A home-manager module that renders `config.toml` is planned (milestone 8). CI-equivalent verification is `nix flake check`.
