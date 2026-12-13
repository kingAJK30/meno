{
  description = "Meno: a TUI study tool with spaced repetition and local-LLM question generation";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      # Tesseract reads scanned pages (see docs/configuration.md). It is wrapped onto
      # the program's PATH, with the language data chosen here: English, Spanish, French, German, Portuguese and Italian by default.
      #
      # The data is tessdata_fast (as Debian and Ubuntu ship), not nixpkgs' standard
      # tessdata: on a scanned Spanish textbook it read more words right (99.4% against
      # 99.1%) in two-thirds of the time. A language without a hash here gets the standard data.
      tessdataFastHashes = {
        eng = "sha256-fUMivSp3SXJIeWg/w5EstULxmQbIO8waUhMlVkJxcLI=";
        spa = "sha256-by4E0Cd0oY8BvtRLERHyzX87p6ydxDc80/iYpA6mtGQ=";
        fra = "sha256-ztA3Vi6MgMExIt7OKN1HfTma+AkRooeRpmpjrB40Rco=";
        deu = "sha256-GdIZu7ZnLIadIKljbGgWqB65pxeWy5Pr4MsVMOLNsi0=";
        por = "sha256-xJMrk3IHqVFLdRTVGLkxqZk4wCoopaWlU/hZntWLfes=";
        ita = "sha256-uPieHnhRGNrE1RrgQsAppk7bXD7kLvcwJ6bUEnSNiCc=";
      };
      tessdataFor = pkgs: lang:
        if tessdataFastHashes ? ${lang} then
          pkgs.fetchurl {
            url = "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/${lang}.traineddata";
            hash = tessdataFastHashes.${lang};
          }
        else pkgs.tesseract.languages.${lang};
      # Tesseract's wrapper needs English present to start.
      tesseractFor = pkgs: languages: pkgs.tesseract.override {
        tessdata = map (tessdataFor pkgs) (pkgs.lib.unique ([ "eng" ] ++ languages));
      };
      build = pkgs: { pname, crate, description, mainProgram, testFlags, ocrLanguages ? [ "eng" "spa" "fra" "deu" "por" "ita" ] }: pkgs.rustPlatform.buildRustPackage {
        inherit pname;
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
        src = pkgs.lib.cleanSource ./.;
        cargoLock.lockFile = ./Cargo.lock;
        nativeBuildInputs = [ pkgs.pkg-config pkgs.makeWrapper ];
        buildInputs = [ pkgs.sqlite ];
        nativeCheckInputs = [ (tesseractFor pkgs ocrLanguages) ];
        postInstall = ''
          wrapProgram $out/bin/${mainProgram} --prefix PATH : ${pkgs.lib.makeBinPath [ (tesseractFor pkgs ocrLanguages) ]}
        '';
        cargoBuildFlags = [ "-p" crate ];
        cargoTestFlags = testFlags;
        meta = {
          inherit description mainProgram;
          license = pkgs.lib.licenses.mit;
          platforms = pkgs.lib.platforms.unix;
        };
      };
      meno = pkgs: args: build pkgs ({
        pname = "meno";
        crate = "meno-tui";
        description = "TUI study tool with spaced repetition and local-LLM question generation";
        mainProgram = "meno";
        testFlags = [ "--workspace" ];
      } // args);
      meno-web = pkgs: args: build pkgs ({
        pname = "meno-web";
        crate = "meno-web";
        description = "Web front-end for Meno, served on a local port";
        mainProgram = "meno-web";
        testFlags = [ "-p" "meno-web" ];
      } // args);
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

      lib.mkMeno = pkgs: meno pkgs { };
      lib.mkMenoWeb = pkgs: meno-web pkgs { };
      # With other Tesseract languages: `meno.lib.mkMenoWith pkgs { ocrLanguages = [ "eng" "spa" ]; }`.
      lib.mkMenoWith = meno;
      lib.mkMenoWebWith = meno-web;

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer cargo-watch pkg-config sqlite (tesseractFor pkgs [ "eng" "spa" ]) ];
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
