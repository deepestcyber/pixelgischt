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
          # nixpkgs links rusqlite against its own SQLite, not the bundled one.
          nativeBuildInputs = [ pkgs.pkg-config ];
          buildInputs = [ pkgs.sqlite ];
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
          settings = pkgs.writeText "harbour.toml" (
            ''
              forwarded = ${lib.boolToString cfg.forwarded}
              database = "/var/lib/${unit}/harbour.sqlite"
            ''
            + lib.optionalString (cfg.tokenFile != null) ''
              token_file = "/run/credentials/${unit}.service/token"
            ''
          );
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

            tokenFile = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "/run/secrets/harbour-token";
              description = ''
                File with a token of at least 16 characters, taken only while
                harbour's database has no installation: it becomes the token
                of the first, "main", so a gangway set up before the
                database docks as before. A string, not a path, so the token
                stays out of the Nix store. The database is in
                /var/lib/pixelgischt-harbour. Its admins and installations
                are made with the command pixelgischt-harbour, as root, which
                runs harbour as the service's user:
                `echo PASSWORD | pixelgischt-harbour admin add NAME`, then at
                /admin, or `pixelgischt-harbour installation add NAME`.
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
            # harbour's commands, run as the service's dynamic user on its
            # state directory, so the database stays the service's.
            environment.systemPackages = [
              (pkgs.writeShellScriptBin unit ''
                exec ${pkgs.systemd}/bin/systemd-run --quiet --wait --pipe --collect \
                  --property=DynamicUser=yes --property=User=${unit} \
                  --property=StateDirectory=${unit} \
                  ${lib.getExe cfg.package} --config ${settings} "$@"
              '')
            ];
            systemd.services.${unit} = {
              description = "pixelgischt harbour";
              wantedBy = [ "multi-user.target" ];
              after = [ "network.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} --listen ${cfg.listen} --config ${settings}";
                LoadCredential = lib.mkIf (cfg.tokenFile != null) "token:${cfg.tokenFile}";
                StateDirectory = unit;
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
        # gangway with its display and its answer back.
        harbour = pkgs.testers.runNixOSTest {
          name = "pixelgischt-harbour";
          nodes.machine = {
            imports = [ self.nixosModules.harbour ];
            services.pixelgischt-harbour = {
              enable = true;
              forwarded = false;
              tokenFile = "/etc/harbour-test-token";
            };
            environment.etc."harbour-test-token".text = "0123456789abcdef\n";
            environment.systemPackages = [ pkgs.curl ];
          };
          testScript = ''
            import json
            machine.wait_for_unit("pixelgischt-harbour.service")
            machine.wait_for_open_port(8787)
            dock = "http://127.0.0.1:8787/api/dock?display=hall"
            machine.succeed("curl -sf http://127.0.0.1:8787/d/hall | grep -q RTCPeerConnection")
            machine.succeed(f"test $(curl -s -o /dev/null -w '%{{http_code}}' '{dock}') = 403")
            machine.succeed("(curl -sf -X POST -d '{\"sdp\":\"offer\"}' http://127.0.0.1:8787/api/offer/hall > /tmp/answer) &")
            auth = "-H 'Authorization: Bearer 0123456789abcdef'"
            offer = json.loads(machine.succeed(f"curl -sf {auth} '{dock}'"))
            assert offer["sdp"] == "offer" and offer["display"] == "hall", offer
            machine.succeed(f"curl -sf {auth} -X POST -d '{{\"sdp\":\"answer\"}}' http://127.0.0.1:8787/api/answer/{offer['id']}")
            machine.wait_until_succeeds("grep -q '\"answer\"' /tmp/answer")
            # The token became installation "main", kept in the database.
            machine.succeed("test -s /var/lib/pixelgischt-harbour/harbour.sqlite")
            machine.succeed("pixelgischt-harbour installation list | grep -qx main")
            machine.succeed("echo 'a long password here' | pixelgischt-harbour admin add anna")
            login = "curl -s -o /dev/null -w '%{http_code}' -d 'name=anna&password=a+long+password+here' http://127.0.0.1:8787/admin/login"
            machine.succeed(f"test $({login}) = 303")
          '';
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
