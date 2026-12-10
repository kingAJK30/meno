# NixOS module: `programs.meno.enable` puts meno on the system PATH.
# Per-user settings are best managed with the Home Manager module.
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.programs.meno;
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
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
  };
}
