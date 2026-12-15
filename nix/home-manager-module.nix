# Home Manager module: `programs.meno`.
#
#   programs.meno = {
#     enable = true;
#     settings = {
#       llm = { base_url = "http://localhost:11434/v1"; model = "qwen3.5:4b"; };
#       generation.count = 5;
#     };
#   };
#
# `settings` is rendered to ~/.config/meno/config.toml. Keep API keys out of it:
# the store is world-readable. Use `llm.api_key_env` and export the variable.
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.programs.meno;
  toml = pkgs.formats.toml { };
in
{
  options.programs.meno = {
    enable = lib.mkEnableOption "Meno, a TUI study tool";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "meno.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The meno package to install.";
    };

    settings = lib.mkOption {
      type = toml.type;
      default = { };
      example = lib.literalExpression ''
        {
          llm = { base_url = "http://localhost:11434/v1"; model = "qwen3.5:4b"; };
          study.retention = 0.9;
          generation.count = 5;
        }
      '';
      description = ''
        Contents of `config.toml`; see the README for every option. When set,
        the file is managed by Nix and read-only, so the in-app settings
        screen applies changes for the current session only.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];
    xdg.configFile."meno/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = toml.generate "meno-config.toml" cfg.settings;
    };
  };
}
