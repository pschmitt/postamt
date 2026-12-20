{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.postamt;
  settingsFormat = pkgs.formats.toml { };
  configFile = settingsFormat.generate "postamt.toml" cfg.settings;
in
{
  options.services.postamt = {
    enable = lib.mkEnableOption "the postamt parcel counter";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.postamt;
      defaultText = lib.literalExpression "postamt.packages.\${system}.postamt";
      description = "The postamt package.";
    };

    settings = lib.mkOption {
      inherit (settingsFormat) type;
      default = { };
      example = lib.literalExpression ''
        {
          display = {
            subtitle = "Paketannahme bei Schmitt, EG links";
            footer = "Bitte klingeln.";
            token_file = "/run/secrets/postamt-display-token";
          };
        }
      '';
      description = ''
        postamt configuration (see `examples/config.toml`). The display token
        is a file path (`display.token_file`), readable by the service.
      '';
    };

    nginx = {
      enable = lib.mkEnableOption "an nginx virtual host proxying to postamt";
      hostName = lib.mkOption {
        type = lib.types.str;
        example = "postamt.example.org";
        description = ''
          Virtual host name. Put the app behind your own authentication;
          `/display*` stays reachable for the e-ink display and checks its
          token itself.
        '';
      };
    };
  };

  config = lib.mkIf cfg.enable {
    services.postamt.settings = {
      listen = lib.mkDefault "127.0.0.1:7790";
      database = lib.mkDefault "/var/lib/postamt/postamt.sqlite3";
      # Reads the recipient from a photo of the label: German and English.
      ocr.command = lib.mkDefault (
        lib.getExe' (pkgs.tesseract.override {
          enableLanguages = [
            "deu"
            "eng"
          ];
        }) "tesseract"
      );
    };

    systemd.services.postamt = {
      description = "postamt parcel counter";
      wantedBy = [ "multi-user.target" ];
      after = [ "network.target" ];
      restartTriggers = [ configFile ];
      environment = {
        POSTAMT_CONFIG = configFile;
        POSTAMT_LOG_JSON = "true";
        RUST_LOG = lib.mkDefault "postamt=info,tower_http=info";
      };
      serviceConfig = {
        ExecStartPre = "${lib.getExe cfg.package} check-config";
        ExecStart = "${lib.getExe cfg.package} serve";
        DynamicUser = true;
        StateDirectory = "postamt";
        StateDirectoryMode = "0700";
        Restart = "on-failure";
        RestartSec = 5;
        # Hardening
        CapabilityBoundingSet = "";
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        NoNewPrivileges = true;
        PrivateDevices = true;
        PrivateTmp = true;
        ProtectClock = true;
        ProtectControlGroups = true;
        ProtectHome = true;
        ProtectHostname = true;
        ProtectKernelLogs = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        ProtectProc = "invisible";
        ProtectSystem = "strict";
        RestrictAddressFamilies = [
          "AF_INET"
          "AF_INET6"
          "AF_UNIX"
        ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        RestrictSUIDSGID = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = [
          "@system-service"
          "~@privileged"
        ];
        UMask = "0077";
      };
    };

    services.nginx.virtualHosts = lib.mkIf cfg.nginx.enable {
      ${cfg.nginx.hostName} = {
        forceSSL = lib.mkDefault true;
        locations."/" = {
          proxyPass = "http://${cfg.settings.listen}";
          recommendedProxySettings = true;
          extraConfig = ''
            # Live updates (server-sent events): no buffering.
            proxy_buffering off;
            proxy_read_timeout 1h;
          '';
        };
      };
    };
  };
}
