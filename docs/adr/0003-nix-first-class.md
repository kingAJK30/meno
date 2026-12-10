# 0003: NixOS support is first-class

Status: accepted

The repo ships a flake with a package, overlay, app, dev shell and checks. Dependencies must build in the Nix sandbox. nixpkgs forces `libsqlite3-sys` to link the system SQLite, so the flake supplies `sqlite` and `pkg-config`; non-Nix builds use rusqlite's bundled SQLite. The HTTP client uses rustls, so no OpenSSL is needed. A home-manager module that renders `config.toml` is planned (milestone 8). Verification is `nix flake check`.
