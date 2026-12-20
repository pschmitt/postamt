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

    ocr = {
      engine = lib.mkOption {
        type = lib.types.enum [
          "tesseract"
          "rapidocr"
        ];
        default = "tesseract";
        description = ''
          What reads the recipient off label photos. `rapidocr` (PaddleOCR
          models on ONNX Runtime) reads photographed labels much better and
          faster; it runs as its own service, `postamt-rapidocr`. Tesseract
          stays the fallback when it does not answer.
        '';
      };

      rapidocr = {
        package = lib.mkOption {
          type = lib.types.package;
          default = self.packages.${pkgs.stdenv.hostPlatform.system}.postamt-rapidocr;
          defaultText = lib.literalExpression "postamt.packages.\${system}.postamt-rapidocr";
          description = "The RapidOCR service.";
        };
        listen = lib.mkOption {
          type = lib.types.str;
          default = "127.0.0.1:7791";
          description = "Where the RapidOCR service listens (host:port).";
        };
        threads = lib.mkOption {
          type = lib.types.ints.positive;
          default = 4;
          description = "ONNX Runtime threads. More than a few is slower, not faster.";
        };
        maxSide = lib.mkOption {
          type = lib.types.ints.positive;
          default = 1024;
          description = ''
            Photos are scaled to this many pixels on their long side. Address
            text is large: 1024 reads as many labels as 1600, faster.
          '';
        };
      };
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
      ocr = {
        inherit (cfg.ocr) engine;
        rapidocr_url = lib.mkIf (cfg.ocr.engine == "rapidocr") "http://${cfg.ocr.rapidocr.listen}";
        command = lib.mkDefault (
          lib.getExe' (pkgs.tesseract.override {
            enableLanguages = [
              "deu"
              "eng"
            ];
          }) "tesseract"
        );
      };
    };

    systemd.services.postamt-rapidocr = lib.mkIf (cfg.ocr.engine == "rapidocr") {
      description = "postamt label reader (RapidOCR)";
      wantedBy = [ "multi-user.target" ];
      after = [ "network.target" ];
      serviceConfig = {
        ExecStart = lib.escapeShellArgs [
          (lib.getExe cfg.ocr.rapidocr.package)
          "--listen"
          cfg.ocr.rapidocr.listen
          "--threads"
          (toString cfg.ocr.rapidocr.threads)
          "--max-side"
          (toString cfg.ocr.rapidocr.maxSide)
        ];
        DynamicUser = true;
        CacheDirectory = "postamt-rapidocr";
        Environment = [
          "HOME=/var/cache/postamt-rapidocr"
          "OMP_NUM_THREADS=${toString cfg.ocr.rapidocr.threads}"
        ];
        Restart = "on-failure";
        RestartSec = 5;
        # Hardening (no MemoryDenyWriteExecute: ONNX Runtime may need it).
        CapabilityBoundingSet = "";
        LockPersonality = true;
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

    systemd.services.postamt = {
      description = "postamt parcel counter";
      wantedBy = [ "multi-user.target" ];
      after = [
        "network.target"
      ]
      ++ lib.optional (cfg.ocr.engine == "rapidocr") "postamt-rapidocr.service";
      wants = lib.optional (cfg.ocr.engine == "rapidocr") "postamt-rapidocr.service";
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
