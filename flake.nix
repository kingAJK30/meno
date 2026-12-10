{
  description = "Meno: a TUI study tool with spaced repetition and local-LLM question generation";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      meno = pkgs: pkgs.rustPlatform.buildRustPackage {
        pname = "meno";
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
        src = pkgs.lib.cleanSource ./.;
        cargoLock.lockFile = ./Cargo.lock;
        nativeBuildInputs = [ pkgs.pkg-config ];
        buildInputs = [ pkgs.sqlite ];
        cargoBuildFlags = [ "-p" "meno" ];
        cargoTestFlags = [ "--workspace" ];
        meta = {
          description = "TUI study tool with spaced repetition and local-LLM question generation";
          mainProgram = "meno";
          license = pkgs.lib.licenses.mit;
          platforms = pkgs.lib.platforms.unix;
        };
      };
    in
    {
      packages = forAll (pkgs: rec {
        meno = self.lib.mkMeno pkgs;
        default = meno;
      });

      apps = forAll (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/meno";
          meta.description = "Meno study tool";
        };
      });

      overlays.default = final: _prev: { meno = self.lib.mkMeno final; };

      homeModules.default = import ./nix/home-manager-module.nix self;
      nixosModules.default = import ./nix/nixos-module.nix self;

      lib.mkMeno = meno;

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer cargo-watch pkg-config sqlite ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });

      checks = forAll (pkgs: { meno = self.packages.${pkgs.stdenv.hostPlatform.system}.default; });

      formatter = forAll (pkgs: pkgs.nixpkgs-fmt);
    };
}
