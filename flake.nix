{
  description = "pixelgischt: games on a contested Pixelflut display";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
    in
    {
      packages = forAll (pkgs: {
        # harbour, the server on the internet (ADR 18). Only its crate is
        # built and tested; the workspace comes along for Cargo.
        harbour = pkgs.rustPlatform.buildRustPackage {
          pname = "harbour";
          inherit version;
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [
            "-p"
            "harbour"
          ];
          cargoTestFlags = [
            "-p"
            "harbour"
          ];
          meta.mainProgram = "harbour";
        };
      });

      nixosModules.harbour =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.pixelgischt-harbour;
          unit = "pixelgischt-harbour";
          settings = pkgs.writeText "harbour.toml" ''
            forwarded = ${lib.boolToString cfg.forwarded}
            ${lib.concatStrings (
              lib.mapAttrsToList (name: _: ''
                [displays.${name}]
                token_file = "/run/credentials/${unit}.service/${name}"
              '') cfg.displays
            )}
          '';
        in
        {
          options.services.pixelgischt-harbour = {
            enable = lib.mkEnableOption "harbour, which serves pixelgischt's web app for phones";

            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.harbour;
              description = "The harbour package.";
            };

            listen = lib.mkOption {
              type = lib.types.str;
              default = "127.0.0.1:8787";
              description = "Where harbour listens for HTTP, as HOST:PORT.";
            };

            forwarded = lib.mkOption {
              type = lib.types.bool;
              default = true;
              description = ''
                Whether requests come through a reverse proxy that appends the
                client's address to X-Forwarded-For, as Caddy does. Then the
                last entry counts for the limits per address.
              '';
            };

            displays = lib.mkOption {
              type = lib.types.attrsOf (
                lib.types.submodule {
                  options.tokenFile = lib.mkOption {
                    type = lib.types.str;
                    example = "/run/secrets/harbour-wall";
                    description = ''
                      File with the token the display's gangway logs in
                      with, at least 16 characters. A string, not a path, so
                      the token stays out of the Nix store.
                    '';
                  };
                }
              );
              example = {
                wall.tokenFile = "/run/secrets/harbour-wall";
              };
              description = ''
                The displays by name: lower-case letters, digits and -, at
                most 32. Phones open /d/NAME.
              '';
            };

            virtualHost = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "harbour.example.org";
              description = ''
                If set, adds a Caddy virtual host with this name that
                proxies to harbour. Caddy must be enabled elsewhere.
              '';
            };
          };

          config = lib.mkIf cfg.enable {
            systemd.services.${unit} = {
              description = "pixelgischt harbour";
              wantedBy = [ "multi-user.target" ];
              after = [ "network.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} --listen ${cfg.listen} --config ${settings}";
                LoadCredential = lib.mapAttrsToList (name: display: "${name}:${display.tokenFile}") cfg.displays;
                DynamicUser = true;
                Restart = "on-failure";
                NoNewPrivileges = true;
                ProtectSystem = "strict";
                ProtectHome = true;
                PrivateTmp = true;
                PrivateDevices = true;
                ProtectKernelTunables = true;
                ProtectKernelModules = true;
                ProtectControlGroups = true;
                RestrictAddressFamilies = [
                  "AF_INET"
                  "AF_INET6"
                ];
                RestrictNamespaces = true;
                LockPersonality = true;
                MemoryDenyWriteExecute = true;
                SystemCallArchitectures = "native";
                CapabilityBoundingSet = "";
              };
            };

            services.caddy.virtualHosts = lib.mkIf (cfg.virtualHost != null) {
              ${cfg.virtualHost}.extraConfig = ''
                reverse_proxy ${cfg.listen}
              '';
            };
          };
        };

      checks = forAll (pkgs: {
        # A VM with the module: the page, the token, and one offer passed to
        # the gangway and its answer back.
        harbour = pkgs.testers.runNixOSTest {
          name = "pixelgischt-harbour";
          nodes.machine = {
            imports = [ self.nixosModules.harbour ];
            services.pixelgischt-harbour = {
              enable = true;
              forwarded = false;
              displays.test.tokenFile = "/etc/harbour-test-token";
            };
            environment.etc."harbour-test-token".text = "0123456789abcdef\n";
            environment.systemPackages = [ pkgs.curl ];
          };
          testScript = ''
            import json
            machine.wait_for_unit("pixelgischt-harbour.service")
            machine.wait_for_open_port(8787)
            machine.succeed("curl -sf http://127.0.0.1:8787/d/test | grep -q RTCPeerConnection")
            machine.succeed("test $(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8787/api/dock/test) = 403")
            machine.succeed("(curl -sf -X POST -d '{\"sdp\":\"offer\"}' http://127.0.0.1:8787/api/offer/test > /tmp/answer) &")
            auth = "-H 'Authorization: Bearer 0123456789abcdef'"
            offer = json.loads(machine.succeed(f"curl -sf {auth} http://127.0.0.1:8787/api/dock/test"))
            assert offer["sdp"] == "offer", offer
            machine.succeed(f"curl -sf {auth} -X POST -d '{{\"sdp\":\"answer\"}}' http://127.0.0.1:8787/api/answer/test/{offer['id']}")
            machine.wait_until_succeeds("grep -q '\"answer\"' /tmp/answer")
          '';
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
