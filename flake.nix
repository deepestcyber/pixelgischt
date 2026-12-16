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
      packages = forAll (
        pkgs:
        let
          # Every binary of the workspace, built and tested once; the
          # packages below take theirs from it, so that each brings only
          # what it runs.
          workspace = pkgs.rustPlatform.buildRustPackage {
            pname = "pixelgischt-workspace";
            inherit version;
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./crates
                # The shipped games, which tests play.
                ./games
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            # nixpkgs links rusqlite against its own SQLite, not the bundled one,
            # and aws-lc-sys against its AWS-LC (it sets AWS_LC_SYS_USE_SYSTEM).
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [
              pkgs.sqlite
              pkgs.aws-lc
            ];
            cargoBuildFlags = [ "--workspace" ];
            cargoTestFlags = [ "--workspace" ];
          };
          # A package of `bins` from the workspace, copied, so that it does
          # not hold on to the others.
          slice =
            name: bins: extra:
            pkgs.runCommand name
              (
                {
                  inherit version;
                  meta.mainProgram = name;
                }
                // extra.attrs or { }
              )
              ''
                mkdir -p $out/bin
                ${pkgs.lib.concatMapStringsSep "\n" (bin: "cp ${workspace}/bin/${bin} $out/bin/") bins}
                ${extra.script or ""}
              '';
        in
        rec {
          # harbour, the server on the internet (ADR 18).
          harbour = slice "harbour" [ "harbour" ] { };
          # The captain finds the helm next to itself.
          captain = slice "captain" [
            "captain"
            "helm"
          ] { };
          sailor = slice "sailor" [ "sailor" ] { };
          spyglass = slice "spyglass" [ "spyglass" ] { };
          # drydock opens its window through libX11 and libXcursor, which it
          # loads when it runs; headless it needs neither.
          drydock = slice "drydock" [ "drydock" ] {
            attrs.nativeBuildInputs = [ pkgs.makeWrapper ];
            script = ''
              wrapProgram $out/bin/drydock --prefix LD_LIBRARY_PATH : ${
                pkgs.lib.makeLibraryPath [
                  pkgs.libx11
                  pkgs.libxcursor
                ]
              }
            '';
          };
          default = pkgs.symlinkJoin {
            name = "pixelgischt-${version}";
            paths = [
              captain
              sailor
              harbour
              drydock
              spyglass
            ];
          };
        }
      );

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
          # The database is in /var/lib/pixelgischt-harbour. Its admins and
          # installations are made with the command pixelgischt-harbour, as
          # root, which runs harbour as the service's user:
          # `echo PASSWORD | pixelgischt-harbour admin add NAME`, then at
          # /admin, or `pixelgischt-harbour installation add NAME` and
          # `pixelgischt-harbour installation key NAME KEY`.
          settings = pkgs.writeText "harbour.toml" ''
            forwarded = ${lib.boolToString cfg.forwarded}
            database = "/var/lib/${unit}/harbour.sqlite"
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
        # Every package built, the workspace's tests run once on the way;
        # each binary says the workspace's version, and the helm lies next
        # to the captain.
        packages =
          let
            built = self.packages.${pkgs.stdenv.hostPlatform.system};
          in
          pkgs.runCommand "pixelgischt-packages" { } ''
            for bin in captain sailor harbour drydock spyglass; do
              ${built.default}/bin/$bin --version | grep -qx "$bin ${version}" \
                || { echo "$bin does not say ${version}"; exit 1; }
            done
            test -x ${built.captain}/bin/helm
            test -x ${built.default}/bin/helm
            touch $out
          '';
        # A VM with the module: an installation with a captain's key, made
        # and used with openssl, which logs in by signing a challenge, and
        # an admin who enters a display, whose page is then served.
        harbour = pkgs.testers.runNixOSTest {
          name = "pixelgischt-harbour";
          nodes.machine = {
            imports = [ self.nixosModules.harbour ];
            services.pixelgischt-harbour = {
              enable = true;
              forwarded = false;
            };
            environment.systemPackages = [
              pkgs.curl
              pkgs.jq
              pkgs.openssl
              (pkgs.writeShellScriptBin "log-in" ''
                # Logs in to harbour at 127.0.0.1:8787 with /root/captain.pem;
                # prints the session. The message: the context, the host's
                # length (two bytes) and the host, the challenge.
                set -euo pipefail
                host=127.0.0.1:8787
                key=$(cat /root/captain.pub)
                challenge=$(curl -sf -X POST http://$host/api/challenge | jq -r .challenge)
                {
                  printf 'pixelgischt captain login 1\0'
                  printf "\\x00\\x$(printf %02x ''${#host})%s" "$host"
                  printf '%s' "$challenge" | xxd -r -p
                } > /tmp/message
                signature=$(openssl pkeyutl -sign -rawin -inkey /root/captain.pem -in /tmp/message | xxd -p -c 256)
                curl -sf -X POST http://$host/api/login \
                  -d "{\"key\":\"$key\",\"challenge\":\"$challenge\",\"signature\":\"$signature\"}" \
                  | jq -r .session
              '')
              pkgs.xxd
            ];
          };
          testScript = ''
            machine.wait_for_unit("pixelgischt-harbour.service")
            machine.wait_for_open_port(8787)
            base = "http://127.0.0.1:8787"
            # The version known is not the list's: harbour answers at once.
            dock = f"{base}/api/dock?displays=none"
            status = "curl -s -o /dev/null -w '%{http_code}'"
            machine.succeed(f"test $({status} {base}/d/hall) = 404")
            machine.succeed(f"test $({status} '{dock}') = 403")
            # A captain's key, registered with the installation.
            machine.succeed("openssl genpkey -algorithm ed25519 -out /root/captain.pem")
            machine.succeed(
                "echo ed25519:$(openssl pkey -in /root/captain.pem -pubout -outform DER"
                " | tail -c 32 | xxd -p -c 64) > /root/captain.pub"
            )
            key = machine.succeed("cat /root/captain.pub").strip()
            machine.succeed("pixelgischt-harbour installation add hall")
            machine.fail("log-in")
            machine.succeed(f"pixelgischt-harbour installation key hall {key}")
            machine.succeed(f"pixelgischt-harbour installation list | grep -qx 'hall {key}'")
            session = machine.succeed("log-in").strip()
            assert len(session) == 64, session
            auth = f"-H 'Authorization: Bearer {session}'"
            machine.succeed(f"test $({status} {auth} '{dock}') = 204")
            # Sailors ask where the captain is: the pin of its key, then the
            # address it tells.
            crew = f"{base}/api/crew/hall"
            machine.succeed(f"curl -sf {crew} | jq -e '.address == null and (.pin | startswith(\"sha256:\"))'")
            told = f"curl -sf {auth} -d '{{\"address\":\"[fd00::9]:1339\"}}' {base}/api/crew"
            machine.succeed(told)
            machine.succeed(f"curl -sf {crew} | jq -e '.address == \"[fd00::9]:1339\"'")
            machine.succeed("test -s /var/lib/pixelgischt-harbour/harbour.sqlite")
            # An admin enters display hall; the page and the captain's list have it.
            machine.succeed("echo 'a long password here' | pixelgischt-harbour admin add anna")
            cookie = machine.succeed(
                f"curl -s -D - -o /dev/null -d 'name=anna&password=a+long+password+here' {base}/admin/login"
                " | grep -i '^set-cookie' | sed 's/.*harbour_session=\\([^;]*\\).*/\\1/'"
            ).strip()
            added = (
                f"{status} -H 'Cookie: harbour_session={cookie}' -d name=hall"
                " --data-urlencode 'address=[fd00::5]:1337' --data-urlencode 'title=Foyer im 1. OG'"
                f" {base}/admin/installations/hall/displays"
            )
            machine.succeed(f"test $({added}) = 303")
            machine.succeed(f"curl -sf {base}/d/hall | grep -q RTCPeerConnection")
            machine.succeed(f"curl -sf {auth} {base}/api/displays | jq -e '.displays[0].address == \"[fd00::5]:1337\"'")
          '';
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
