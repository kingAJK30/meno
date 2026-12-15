# NixOS module: `services.meno-web` runs the web front-end as a service.
#
#   services.meno-web = {
#     enable = true;
#     # Listening beyond loopback needs a token. Put it in a root-only file:
#     #   MENO_WEB_TOKEN=some-long-random-string
#     address = "0.0.0.0";
#     environmentFile = "/run/secrets/meno-web";
#     settings.llm = { base_url = "http://localhost:11434/v1"; model = "qwen3.5:4b"; };
#   };
#
# The library lives in /var/lib/meno-web. Put a TLS-terminating reverse proxy
# in front of it before exposing it beyond a trusted network.
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.meno-web;
  toml = pkgs.formats.toml { };
in
{
  options.services.meno-web = {
    enable = lib.mkEnableOption "the Meno web front-end";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "meno.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The meno package to run (it serves the web front-end with `meno web`).";
    };

    address = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      description = "Address to listen on. Anything but loopback requires `environmentFile` to set `MENO_WEB_TOKEN`.";
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 7878;
      description = "Port to listen on.";
    };

    environmentFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "A file of `NAME=value` lines read by systemd, holding `MENO_WEB_TOKEN` and any model API key.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open the port in the firewall.";
    };

    settings = lib.mkOption {
      type = toml.type;
      default = { };
      description = ''
        Contents of `config.toml`. The file is managed by Nix and read-only,
        so the settings page applies changes until the service restarts.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ cfg.port ];

    systemd.services.meno-web = {
      description = "Meno web front-end";
      wantedBy = [ "multi-user.target" ];
      after = [ "network.target" ];
      serviceConfig = {
        ExecStart = lib.escapeShellArgs ([
          "${cfg.package}/bin/meno" "web"
          "--bind" "${cfg.address}:${toString cfg.port}"
          "--db" "/var/lib/meno-web/meno.db"
          "--config" (if cfg.settings == { } then "/var/lib/meno-web/config.toml" else toml.generate "meno-config.toml" cfg.settings)
        ]);
        EnvironmentFile = lib.mkIf (cfg.environmentFile != null) cfg.environmentFile;
        DynamicUser = true;
        StateDirectory = "meno-web";
        Restart = "on-failure";
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
      };
    };
  };
}
