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
          workspace = build pkgs { };
          build =
            p: extra:
            p.rustPlatform.buildRustPackage (
              {
                pname = "pixelgischt-workspace";
                inherit version;
                src = pkgs.lib.fileset.toSource {
                  root = ./.;
                  fileset = pkgs.lib.fileset.unions [
                    ./Cargo.toml
                    ./Cargo.lock
                    # Its lints, for the clippy check.
                    ./clippy.toml
                    ./crates
                    # The shipped games, which tests play.
                    ./games
                  ];
                };
                cargoLock.lockFile = ./Cargo.lock;
                # nixpkgs links rusqlite against its own SQLite, not the bundled one,
                # and aws-lc-sys against its AWS-LC (it sets AWS_LC_SYS_USE_SYSTEM).
                nativeBuildInputs = [ p.buildPackages.pkg-config ];
                buildInputs = [
                  p.sqlite
                  p.aws-lc
                ];
                cargoBuildFlags = [ "--workspace" ];
                cargoTestFlags = [ "--workspace" ];
              }
              // extra
            );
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
          # The whole workspace, built and tested.
          inherit workspace;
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
          # shipyard starts drydock, the captain and sailors (ADR 42); in
          # the store they are not beside it, so it is told where they are.
          shipyard =
            let
              fleet = pkgs.symlinkJoin {
                name = "shipyard-fleet-${version}";
                paths = [
                  captain
                  sailor
                  drydock
                ];
              };
            in
            slice "shipyard" [ "shipyard" ] {
              attrs.nativeBuildInputs = [ pkgs.makeWrapper ];
              script = ''
                wrapProgram $out/bin/shipyard --add-flags "--bin ${fleet}/bin"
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
              shipyard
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
              # Bodies read whole before harbour sees them, as harbour needs
              # (docs/harbour.md): more than its 64 KiB, so that a body too
              # large reaches it at once and is refused.
              ${cfg.virtualHost}.extraConfig = ''
                request_body {
                  max_size 1MB
                }
                reverse_proxy ${cfg.listen} {
                  request_buffers 128KiB
                }
              '';
            };
          };
        };

      # The captain of an installation, run as a service (ADR 31, ADR 38).
      # Its key is made at the first start in /var/lib/pixelgischt-captain
      # and kept; `pixelgischt-captain key`, as root, prints it for an admin
      # to register with the installation in harbour's office. Displays,
      # games and the figurehead come from harbour.
      nixosModules.captain =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.pixelgischt-captain;
          unit = "pixelgischt-captain";
          state = "/var/lib/${unit}";
          port = lib.toInt (lib.last (lib.splitString ":" cfg.listen));
          # The options every run and the key command share.
          common = [
            "--key"
            "${state}/captain.key"
          ];
          args =
            common
            ++ [
              "--harbour"
              cfg.harbour
              "--listen"
              cfg.listen
              "--cache"
              "/var/cache/${unit}/games"
              "--cache-limit"
              (toString cfg.cacheLimit)
              "--sound-every"
              (toString cfg.soundEvery)
            ]
            ++ lib.optionals (cfg.announce != null) [
              "--announce"
              cfg.announce
            ]
            ++ lib.optionals (cfg.announcePhones != null) [
              "--announce-phones"
              cfg.announcePhones
            ]
            ++ cfg.extraArgs;
        in
        {
          options.services.pixelgischt-captain = {
            enable = lib.mkEnableOption "the captain, which runs pixelgischt's games for an installation";

            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.captain;
              description = "The captain package, with the helm beside the captain.";
            };

            harbour = lib.mkOption {
              type = lib.types.str;
              default = "https://pg.deepcyber.de";
              example = "https://harbour.example.org";
              description = ''
                harbour's URL, over HTTPS (plain HTTP only to this host). The
                captain logs in there with its key, which an admin entered for
                its installation, and gets its displays and games from there.
              '';
            };

            listen = lib.mkOption {
              type = lib.types.str;
              default = "[::]:1339";
              description = "Where sailors log in, as HOST:PORT.";
            };

            announce = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "[fd00::9]:1339";
              description = ''
                Where sailors reach the captain in the LAN, as HOST:PORT, which
                harbour tells them. By default the address of the route to
                harbour with the port of `listen`.
              '';
            };

            announcePhones = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "Where phones reach the captain in the LAN, an IP address; by default the host of `announce`.";
            };

            cacheLimit = lib.mkOption {
              type = lib.types.ints.unsigned;
              default = 1024;
              description = ''
                The most the games' cache may hold, in MiB: past it, the games
                used longest ago go, never those on offer, in a lobby or played.
                0 for no limit.
              '';
            };

            soundEvery = lib.mkOption {
              type = lib.types.ints.unsigned;
              default = 15;
              description = "Minutes from one sounding of the display to the next; 0 takes none.";
            };

            openFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = ''
                Whether to open the port of `listen` for the sailors. The
                phones' WebRTC uses a port the captain picks for each phone and
                reaches out from first.
              '';
            };

            extraArgs = lib.mkOption {
              type = lib.types.listOf lib.types.str;
              default = [ ];
              example = [
                "--trace"
                "/var/lib/pixelgischt-captain/trace.jsonl"
              ];
              description = "More of the captain's options; `captain --help` lists them.";
            };
          };

          config = lib.mkIf cfg.enable {
            # `pixelgischt-captain key` prints the key, made if there is
            # none, as the service's user on its state directory.
            environment.systemPackages = [
              (pkgs.writeShellScriptBin unit ''
                exec ${pkgs.systemd}/bin/systemd-run --quiet --wait --pipe --collect \
                  --property=DynamicUser=yes --property=User=${unit} \
                  --property=StateDirectory=${unit} --property=StateDirectoryMode=0700 \
                  ${lib.getExe cfg.package} ${lib.escapeShellArgs common} "$@"
              '')
            ];
            networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ port ];
            systemd.services.${unit} = {
              description = "pixelgischt captain";
              wantedBy = [ "multi-user.target" ];
              startLimitIntervalSec = 0;
              wants = [ "network-online.target" ];
              after = [ "network-online.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} ${lib.escapeShellArgs args}";
                StateDirectory = unit;
                StateDirectoryMode = "0700";
                CacheDirectory = unit;
                DynamicUser = true;
                # Back after anything, however often (ADR 39).
                Restart = "always";
                RestartSec = 5;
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
                  "AF_UNIX"
                ];
                RestrictNamespaces = true;
                LockPersonality = true;
                MemoryDenyWriteExecute = true;
                SystemCallArchitectures = "native";
                CapabilityBoundingSet = "";
              };
            };
          };
        };

      # Sailors as services, any number on one machine, each following the
      # captain that harbour names for its installation (ADR 29). They keep
      # no state.
      nixosModules.sailor =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.pixelgischt-sailor;
          instance =
            { name, ... }:
            {
              options = {
                harbour = lib.mkOption {
                  type = lib.types.str;
                  default = "https://pg.deepcyber.de";
                  example = "https://harbour.example.org/api/crew/hall";
                  description = ''
                    The URL where harbour names the installation's captain:
                    harbour's, then `/api/crew/` and the installation. harbour's
                    address alone follows the installation its admins chose as
                    the default.
                  '';
                };
                name = lib.mkOption {
                  type = lib.types.strMatching "[A-Za-z0-9._-]{1,24}";
                  default = name;
                  description = ''
                    The name the captain counts the sailor's pixels under and
                    shows in public: letters, digits, -, _ and ., at most 24.
                  '';
                };
                gang = lib.mkOption {
                  type = lib.types.nullOr (lib.types.strMatching "[A-Za-z0-9._-]{1,24}");
                  default = null;
                  example = "galley";
                  description = ''
                    The gang the sailor sails in, whose pixels its own count
                    for too, as a name; none by default.
                  '';
                };
                connections = lib.mkOption {
                  type = lib.types.ints.between 1 64;
                  default = 1;
                  description = "Connections to open to the display; some allow only one per host.";
                };
                extraArgs = lib.mkOption {
                  type = lib.types.listOf lib.types.str;
                  default = [ ];
                  description = "More of the sailor's options; `sailor --help` lists them.";
                };
              };
            };
        in
        {
          options.services.pixelgischt-sailor = {
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.sailor;
              description = "The sailor package.";
            };

            instances = lib.mkOption {
              type = lib.types.attrsOf (lib.types.submodule instance);
              default = { };
              example = {
                deck-1.harbour = "https://harbour.example.org/api/crew/hall";
                deck-2.harbour = "https://harbour.example.org/api/crew/hall";
              };
              description = "The sailors, each a service `pixelgischt-sailor-NAME`.";
            };
          };

          config.systemd.services = lib.mapAttrs' (
            key: sailor:
            lib.nameValuePair "pixelgischt-sailor-${key}" {
              description = "pixelgischt sailor ${sailor.name}";
              wantedBy = [ "multi-user.target" ];
              startLimitIntervalSec = 0;
              wants = [ "network-online.target" ];
              after = [ "network-online.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} ${
                  lib.escapeShellArgs (
                    [
                      "--harbour"
                      sailor.harbour
                      "--name"
                      sailor.name
                      "--connections"
                      (toString sailor.connections)
                    ]
                    ++ lib.optionals (sailor.gang != null) [
                      "--gang"
                      sailor.gang
                    ]
                    ++ sailor.extraArgs
                  )
                }";
                DynamicUser = true;
                # Back after anything, however often (ADR 39).
                Restart = "always";
                RestartSec = 5;
                NoNewPrivileges = true;
                ProtectSystem = "strict";
                ProtectHome = true;
                PrivateTmp = true;
                PrivateDevices = true;
                ProtectKernelTunables = true;
                ProtectKernelModules = true;
                ProtectControlGroups = true;
                # AF_UNIX for name lookups through nscd.
                RestrictAddressFamilies = [
                  "AF_INET"
                  "AF_INET6"
                  "AF_UNIX"
                ];
                RestrictNamespaces = true;
                LockPersonality = true;
                MemoryDenyWriteExecute = true;
                SystemCallArchitectures = "native";
                CapabilityBoundingSet = "";
              };
            }
          ) cfg.instances;
        };

      checks = forAll (pkgs: {
        # The checks before every commit (AGENTS.md), with the toolchain of
        # flake.lock; the workspace's tests run in its build.
        fmt =
          pkgs.runCommand "pixelgischt-fmt"
            {
              nativeBuildInputs = [
                pkgs.cargo
                pkgs.rustfmt
              ];
            }
            ''
              cp -r ${./Cargo.toml} Cargo.toml
              cp -r ${./crates} crates
              cargo fmt --all --check
              touch $out
            '';
        clippy = self.packages.${pkgs.stdenv.hostPlatform.system}.workspace.overrideAttrs (old: {
          pname = "pixelgischt-clippy";
          nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.clippy ];
          buildPhase = ''
            runHook preBuild
            cargo clippy --workspace --all-targets --offline -- -D warnings
            runHook postBuild
          '';
          doCheck = false;
          installPhase = "touch $out";
        });
        # The release's tool and the changelog it reads.
        release =
          pkgs.runCommand "pixelgischt-release-check"
            {
              nativeBuildInputs = [ pkgs.python3 ];
            }
            ''
              mkdir -p tools
              cp -r ${./tools/release} tools/release
              cp ${./CHANGELOG.md} CHANGELOG.md
              cp ${./Cargo.toml} Cargo.toml
              chmod -R u+w tools
              python3 -m unittest discover -s tools/release
              python3 tools/release/check.py
              touch $out
            '';
        # A VM with harbour and the captain's module: the captain makes its
        # key once and keeps it across a restart, prints it for the office,
        # and logs in to harbour once an admin has registered it.
        captain = pkgs.testers.runNixOSTest {
          name = "pixelgischt-captain";
          nodes.machine = {
            imports = [
              self.nixosModules.harbour
              self.nixosModules.captain
            ];
            services.pixelgischt-harbour = {
              enable = true;
              forwarded = false;
            };
            services.pixelgischt-captain = {
              enable = true;
              harbour = "http://127.0.0.1:8787";
              announce = "[fd00::9]:1339";
              soundEvery = 0;
              openFirewall = true;
            };
          };
          testScript = ''
            machine.wait_for_unit("pixelgischt-harbour.service")
            machine.wait_for_unit("pixelgischt-captain.service")
            machine.wait_for_open_port(1339)
            state = "/var/lib/private/pixelgischt-captain"
            machine.wait_until_succeeds(f"test -s {state}/captain.key")
            machine.succeed(f"test $(stat -c %a {state}/captain.key) = 600")
            machine.succeed(f"test $(stat -c %a {state}) = 700")
            key = machine.succeed("pixelgischt-captain key").strip()
            assert key.startswith("ed25519:") and len(key) == 72, key
            # Kept across a restart: made once.
            machine.succeed("systemctl restart pixelgischt-captain.service")
            machine.wait_for_open_port(1339)
            assert machine.succeed("pixelgischt-captain key").strip() == key
            made = machine.succeed("journalctl -u pixelgischt-captain | grep -c 'made a key'").strip()
            assert made == "1", made
            # Unknown to harbour, then registered as an admin would in the
            # office: the captain logs in and asks for its displays.
            machine.succeed("pixelgischt-harbour installation add hall")
            machine.succeed(f"pixelgischt-harbour installation key hall {key}")
            machine.wait_until_succeeds(
                "journalctl -u pixelgischt-captain | grep -q 'harbour lists no display'", timeout=60
            )
            machine.succeed("systemctl is-active pixelgischt-captain.service")
          '';
        };
        # A whole installation on one machine, from the modules: harbour,
        # the captain, two sailors and drydock as the display. An admin
        # enters the display and registers the captain's key; the captain
        # logs in, the sailors find it through harbour and log in over TLS
        # with its pin, and drydock counts what they draw for its sounding.
        crew =
          let
            built = self.packages.${pkgs.stdenv.hostPlatform.system};
          in
          pkgs.testers.runNixOSTest {
            name = "pixelgischt-crew";
            nodes.machine = {
              imports = [
                self.nixosModules.harbour
                self.nixosModules.captain
                self.nixosModules.sailor
              ];
              services.pixelgischt-harbour = {
                enable = true;
                forwarded = false;
              };
              services.pixelgischt-captain = {
                enable = true;
                harbour = "http://127.0.0.1:8787";
                announce = "127.0.0.1:1339";
                # Nothing is played: a sounding each minute is what the
                # crew draws.
                soundEvery = 1;
              };
              services.pixelgischt-sailor.instances = {
                deck-1.harbour = "http://127.0.0.1:8787/api/crew/hall";
                deck-2.harbour = "http://127.0.0.1:8787/api/crew/hall";
              };
              systemd.services.drydock = {
                wantedBy = [ "multi-user.target" ];
                serviceConfig = {
                  ExecStart = "${pkgs.lib.getExe built.drydock} --headless --listen 127.0.0.1:1337 --control 127.0.0.1:1338";
                  DynamicUser = true;
                  PrivateTmp = true;
                };
              };
              environment.systemPackages = [
                pkgs.curl
                pkgs.netcat
              ];
            };
            testScript = ''
              machine.wait_for_unit("pixelgischt-harbour.service")
              machine.wait_for_unit("drydock.service")
              machine.wait_for_open_port(8787)
              machine.wait_for_open_port(1338)
              base = "http://127.0.0.1:8787"
              # The admin's work: an installation, its display, in the office.
              machine.succeed("pixelgischt-harbour installation add hall")
              machine.succeed("echo 'a long password here' | pixelgischt-harbour admin add anna")
              cookie = machine.succeed(
                  f"curl -s -D - -o /dev/null -d 'name=anna&password=a+long+password+here' {base}/admin/login"
                  " | grep -i '^set-cookie' | sed 's/.*harbour_session=\\([^;]*\\).*/\\1/'"
              ).strip()
              added = machine.succeed(
                  f"curl -s -o /dev/null -w '%{{http_code}}' -H 'Cookie: harbour_session={cookie}'"
                  f" -d name=hall -d title=Hall --data-urlencode 'address=127.0.0.1:1337' {base}/admin/installations/hall/displays"
              ).strip()
              assert added == "303", added
              # The captain's key, as an admin pastes it into the office.
              machine.wait_for_unit("pixelgischt-captain.service")
              key = machine.succeed("pixelgischt-captain key").strip()
              machine.succeed(f"pixelgischt-harbour installation key hall {key}")
              machine.wait_until_succeeds(
                  "journalctl -u pixelgischt-captain | grep -q 'harbour lists the displays hall'", timeout=60
              )
              # Both sailors follow it over TLS, with the pin from harbour.
              for deck in ["deck-1", "deck-2"]:
                  machine.wait_until_succeeds(
                      f"journalctl -u pixelgischt-sailor-{deck} | grep -q 'following captain 127.0.0.1:1339 (TLS) as {deck}'",
                      timeout=120,
                  )
              # And draw: drydock counts their pixels.
              machine.wait_until_succeeds(
                  "test $(echo STATS | nc -N -w 2 127.0.0.1 1338 | head -1"
                  " | grep -o ' pixels=[0-9]*' | cut -d= -f2) -gt 1000",
                  timeout=180,
              )
              machine.wait_until_succeeds(
                  "journalctl -u pixelgischt-captain | grep -q 'sounding of display hall'", timeout=120
              )
              # Both sailors on harbour's public page, with their versions.
              for deck in ["deck-1", "deck-2"]:
                  machine.wait_until_succeeds(
                      # grep reads the page whole: with -q it would stop at the
                      # match, and curl fail on writing the rest.
                      f"curl -sf http://127.0.0.1:8787/stats | grep '<header>{deck}</header>' > /dev/null",
                      timeout=30,
                  )
              machine.succeed(
                  "test $(curl -sf http://127.0.0.1:8787/stats"
                  " | grep -c '<dt>Version</dt><dd>${version}, protocol 1</dd>') = 2"
              )
            '';
          };
        # Two sailors on one machine, each its own service with its name,
        # asking harbour for the captain of their installation.
        sailor = pkgs.testers.runNixOSTest {
          name = "pixelgischt-sailor";
          nodes.machine = {
            imports = [
              self.nixosModules.harbour
              self.nixosModules.sailor
            ];
            services.pixelgischt-harbour = {
              enable = true;
              forwarded = false;
            };
            services.pixelgischt-sailor.instances = {
              deck-1.harbour = "http://127.0.0.1:8787/api/crew/hall";
              deck-2 = {
                harbour = "http://127.0.0.1:8787/api/crew/hall";
                name = "Bo.2";
                gang = "galley";
                connections = 2;
              };
            };
          };
          testScript = ''
            machine.wait_for_unit("pixelgischt-harbour.service")
            machine.succeed("pixelgischt-harbour installation add hall")
            for unit, name in [("deck-1", "deck-1"), ("deck-2", "Bo.2")]:
                service = f"pixelgischt-sailor-{unit}.service"
                machine.wait_for_unit(service)
                machine.succeed(f"systemctl show -p ExecStart {service} | grep -q -- '--name {name}'")
                # No captain has told harbour where it is: the sailor asks
                # again and again, and keeps running.
                machine.wait_until_succeeds(
                    f"journalctl -u {service} | grep -q 'logging in at http://127.0.0.1:8787/api/crew/hall'"
                )
            # A gang only where one is given (ADR 43).
            machine.succeed("systemctl show -p ExecStart pixelgischt-sailor-deck-2.service | grep -q -- '--gang galley'")
            machine.fail("systemctl show -p ExecStart pixelgischt-sailor-deck-1.service | grep -q -- '--gang'")
            machine.sleep(5)
            machine.succeed("systemctl is-active pixelgischt-sailor-deck-1.service pixelgischt-sailor-deck-2.service")
            # Killed, the way nothing in the sailor can catch, or ended
            # cleanly by someone, it is back, again and again.
            service = "pixelgischt-sailor-deck-1.service"
            machine.succeed(f"systemctl show -p StartLimitIntervalUSec --value {service} | grep -qx 0")
            for signal in ["KILL", "TERM"] * 3:
                pid = machine.succeed(f"systemctl show -p MainPID --value {service}").strip()
                machine.succeed(f"kill -{signal} {pid}")
                machine.wait_until_succeeds(
                    f"test \"$(systemctl show -p MainPID --value {service})\" != {pid}"
                    f" -a \"$(systemctl show -p MainPID --value {service})\" != 0",
                    timeout=30,
                )
            machine.succeed(f"systemctl is-active {service}")
          '';
        };
        # Every package built, the workspace's tests run once on the way;
        # each binary says the workspace's version, and the helm lies next
        # to the captain.
        packages =
          let
            built = self.packages.${pkgs.stdenv.hostPlatform.system};
          in
          pkgs.runCommand "pixelgischt-packages" { } ''
            for bin in captain sailor harbour drydock spyglass shipyard; do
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
              # Caddy in front, over plain HTTP: no certificate in the VM.
              virtualHost = "http://harbour.test";
            };
            services.caddy.enable = true;
            environment.systemPackages = [
              pkgs.curl
              pkgs.jq
              # Opens 300 requests through Caddy whose bodies come a byte
              # every two seconds, and keeps them going.
              (pkgs.writers.writePython3Bin "slow-bodies" { } ''
                import socket
                import time

                head = (
                    b"POST /api/login HTTP/1.1\r\nHost: harbour.test\r\n"
                    b"Content-Type: application/json\r\n"
                    b"Content-Length: 1000\r\n\r\n"
                )
                slow = []
                for _ in range(300):
                    s = socket.create_connection(("127.0.0.1", 80))
                    s.sendall(head + b"{")
                    slow.append(s)
                print("slow bodies open", flush=True)
                while True:
                    time.sleep(2)
                    for s in slow:
                        s.sendall(b" ")
              '')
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
            # grep reads the page whole: with -q it would stop at the match,
            # and curl fail on writing the rest.
            machine.succeed(f"curl -sf {base}/d/hall | grep RTCPeerConnection > /dev/null")
            machine.succeed(f"curl -sf {auth} {base}/api/displays | jq -e '.displays[0].address == \"[fd00::5]:1337\"'")
            # Bodies that come slowly through Caddy hold Caddy, not harbour:
            # Caddy reads them whole before it passes them on, so harbour
            # still answers everyone else at once (plan 0016, part 5).
            machine.wait_for_unit("caddy.service")
            machine.wait_for_open_port(80)
            proxied = "curl -s -o /dev/null -w '%{http_code}' -H 'Host: harbour.test' --max-time 5"
            machine.succeed(f"test $({proxied} http://127.0.0.1/d/hall) = 200")
            machine.succeed("systemd-run --unit slow-bodies slow-bodies")
            machine.wait_until_succeeds("journalctl -u slow-bodies | grep -q 'slow bodies open'")
            machine.sleep(3)
            for _ in range(5):
                machine.succeed(f"test $({proxied} http://127.0.0.1/d/hall) = 200")
                machine.succeed(f"test $({proxied} -X POST http://127.0.0.1/api/challenge) = 200")
            machine.succeed("systemctl is-active slow-bodies")
          '';
        };
      });

      # What tools/release/archive.py needs besides cargo with the musl
      # targets from rustup: zig and cargo-zigbuild to build the static
      # archives, qemu to check the other architecture's (ADR 38).
      devShells = forAll (pkgs: {
        release = pkgs.mkShell {
          packages = [
            pkgs.zig
            pkgs.cargo-zigbuild
            pkgs.qemu-user
            pkgs.python3
          ];
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
