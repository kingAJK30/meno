# 0003: NixOS support is first-class

Status: accepted

The repo ships a flake with a package, overlay, app, dev shell and checks. Dependencies must build in the Nix sandbox. nixpkgs forces `libsqlite3-sys` to link the system SQLite, so the flake supplies `sqlite` and `pkg-config`; non-Nix builds use rusqlite's bundled SQLite. The HTTP client uses rustls, so no OpenSSL is needed. A Home Manager module (`homeModules.default`) renders `config.toml`, and a NixOS module adds the package; a Nix-managed config is a read-only symlink, which the app detects. Verification is `nix flake check`.
