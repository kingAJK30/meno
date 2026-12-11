{
  description = "Meno: a TUI study tool with spaced repetition and local-LLM question generation";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      build = pkgs: { pname, crate, description, mainProgram, testFlags }: pkgs.rustPlatform.buildRustPackage {
        inherit pname;
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
        src = pkgs.lib.cleanSource ./.;
        cargoLock.lockFile = ./Cargo.lock;
        nativeBuildInputs = [ pkgs.pkg-config ];
        buildInputs = [ pkgs.sqlite ];
        cargoBuildFlags = [ "-p" crate ];
        cargoTestFlags = testFlags;
        meta = {
          inherit description mainProgram;
          license = pkgs.lib.licenses.mit;
          platforms = pkgs.lib.platforms.unix;
        };
      };
      meno = pkgs: build pkgs {
        pname = "meno";
        crate = "meno-tui";
        description = "TUI study tool with spaced repetition and local-LLM question generation";
        mainProgram = "meno";
        testFlags = [ "--workspace" ];
      };
      meno-web = pkgs: build pkgs {
        pname = "meno-web";
        crate = "meno-web";
        description = "Web front-end for Meno, served on a local port";
        mainProgram = "meno-web";
        testFlags = [ "-p" "meno-web" ];
      };
    in
    {
      packages = forAll (pkgs: rec {
        meno = self.lib.mkMeno pkgs;
        meno-web = self.lib.mkMenoWeb pkgs;
        default = meno;
      });

      apps = forAll (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/meno";
          meta.description = "Meno study tool";
        };
        web = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.meno-web}/bin/meno-web";
          meta.description = "Meno in the browser";
        };
      });

      overlays.default = final: _prev: {
        meno = self.lib.mkMeno final;
        meno-web = self.lib.mkMenoWeb final;
      };

      homeModules.default = import ./nix/home-manager-module.nix self;
      nixosModules.default = import ./nix/nixos-module.nix self;
      nixosModules.meno-web = import ./nix/meno-web-module.nix self;

      lib.mkMeno = meno;
      lib.mkMenoWeb = meno-web;

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer cargo-watch pkg-config sqlite ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });

      checks = forAll (pkgs: {
        meno = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        meno-web = self.packages.${pkgs.stdenv.hostPlatform.system}.meno-web;
      });

      formatter = forAll (pkgs: pkgs.nixpkgs-fmt);
    };
}
