{
  description = "pixelgischt WebRTC prototype: signalling server for gangway tests";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: {
        default = pkgs.stdenvNoCC.mkDerivation {
          pname = "pg-proto-server";
          version = "0.1.0";
          src = ./server;
          nativeBuildInputs = [ pkgs.makeWrapper ];
          dontBuild = true;
          installPhase = ''
            runHook preInstall
            install -Dm644 server.py index.html -t $out/share/pg-proto
            makeWrapper ${pkgs.python3}/bin/python3 $out/bin/pg-proto-server \
              --add-flags "-I $out/share/pg-proto/server.py"
            runHook postInstall
          '';
          meta.mainProgram = "pg-proto-server";
        };
      });

      nixosModules.default =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.pg-proto;
        in
        {
          options.services.pg-proto = {
            enable = lib.mkEnableOption "the pixelgischt WebRTC prototype signalling server";

            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              description = "The server package.";
            };

            port = lib.mkOption {
              type = lib.types.port;
              default = 8787;
              description = "Port on 127.0.0.1 the server listens on.";
            };

            environmentFile = lib.mkOption {
              type = lib.types.str;
              example = "/run/secrets/pg-proto.env";
              description = ''
                File with `PROTO_TOKEN=...`, the secret the dock on the LAN
                sends. A string, not a path, so the secret stays out of the
                Nix store.
              '';
            };

            virtualHost = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "deck.example.org";
              description = ''
                If set, adds a Caddy virtual host with this name that proxies
                to the server. Caddy must be enabled elsewhere.
              '';
            };
          };

          config = lib.mkIf cfg.enable {
            systemd.services.pg-proto = {
              description = "pixelgischt WebRTC prototype signalling server";
              wantedBy = [ "multi-user.target" ];
              after = [ "network.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} --bind 127.0.0.1 --port ${toString cfg.port}";
                EnvironmentFile = cfg.environmentFile;
                # phones.log goes to /var/lib/pg-proto.
                StateDirectory = "pg-proto";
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
                reverse_proxy 127.0.0.1:${toString cfg.port}
              '';
            };
          };
        };

      checks = forAll (pkgs: {
        # Boots a VM with the module, serves the page, passes one offer to a
        # fake dock and back, and checks the phone log.
        service = pkgs.testers.runNixOSTest {
          name = "pg-proto";
          nodes.machine = {
            imports = [ self.nixosModules.default ];
            services.pg-proto = {
              enable = true;
              environmentFile = "/etc/pg-proto.env";
            };
            environment.etc."pg-proto.env".text = "PROTO_TOKEN=test-token";
            environment.systemPackages = [ pkgs.curl ];
          };
          testScript = ''
            machine.wait_for_unit("pg-proto.service")
            machine.wait_for_open_port(8787)
            machine.succeed("curl -sf http://127.0.0.1:8787/ | grep -q 'pixelgischt WebRTC test'")

            # Without the token the dock is turned away.
            machine.succeed("test $(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8787/api/dock/t) = 403")

            # A phone offers, the dock takes it and answers.
            machine.succeed("(curl -sf -X POST -d '{\"sdp\":\"offer\"}' http://127.0.0.1:8787/api/offer/t > /tmp/answer) &")
            offer = machine.succeed("curl -sf -H 'X-Token: test-token' http://127.0.0.1:8787/api/dock/t")
            import json
            got = json.loads(offer)
            assert got["sdp"] == "offer", got
            machine.succeed(f"curl -sf -H 'X-Token: test-token' -X POST -d '{{\"sdp\":\"answer\"}}' http://127.0.0.1:8787/api/answer/{got['id']}")
            machine.wait_until_succeeds("grep -q '\"answer\"' /tmp/answer")

            # Phone reports land in the state directory.
            machine.succeed("curl -sf -X POST -d 'hello from a phone' http://127.0.0.1:8787/api/log")
            machine.succeed("grep -q 'hello from a phone' /var/lib/pg-proto/phones.log")
          '';
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
