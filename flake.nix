{
  description = "Hermetic: hermetic API and webhook testing";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    crane.url = "github:ipetkov/crane";
    # Installs the desktop app's JavaScript packages from app/bun.nix,
    # with no network.
    bun2nix.url = "github:nix-community/bun2nix?ref=2.1.2";
    bun2nix.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    { nixpkgs, crane, bun2nix, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # Everything below is built inside the Nix sandbox: no network,
      # no ~/.cargo, only inputs pinned by flake.lock and Cargo.lock.
      mkBuild =
        pkgs:
        let
          craneLib = crane.mkLib pkgs;
          # The CLI and library only: the desktop app in app/ is a separate
          # Cargo project, so editing it never changes (or rebuilds) these.
          # Cargo's own files, the frozen format files the tests load, and
          # the Markdown pages compiled in as the handbook, with the
          # pictures they show (docs/images and docs/diagrams).
          src = pkgs.lib.cleanSourceWith {
            src = pkgs.lib.cleanSource ./.;
            filter =
              path: type:
              !(pkgs.lib.hasPrefix (toString ./app) path)
              && (craneLib.filterCargoSources path type || pkgs.lib.hasInfix "/tests/compat/" path
                || pkgs.lib.hasInfix "/tests/uml/" path
                || pkgs.lib.hasSuffix ".md" path || pkgs.lib.hasInfix "/docs/" path);
          };
          common = {
            inherit src;
            strictDeps = true;
            # The sandbox has no /etc/ssl/certs, and reqwest refuses to start
            # without CA certificates, so builds and tests get a pinned bundle.
            # The built program still uses the system store where it runs.
            SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
          };
          # Dependencies are built once and cached as their own derivation.
          cargoArtifacts = craneLib.buildDepsOnly common;
          hermetic = craneLib.buildPackage (common // { inherit cargoArtifacts; });
        in
        {
          inherit craneLib hermetic;
          checks = {
            inherit hermetic;
            clippy = craneLib.cargoClippy (common // {
              inherit cargoArtifacts;
              cargoClippyExtraArgs = "--all-targets -- --deny warnings";
            });
            fmt = craneLib.cargoFmt { inherit src; };
            test = craneLib.cargoNextest (common // { inherit cargoArtifacts; });
          };
        };

      # The desktop app (app/): `nix build .#app`, also in the sandbox.
      mkApp =
        pkgs:
        let
          lib = pkgs.lib;
          fs = lib.fileset;
          craneLib = crane.mkLib pkgs;
          b2n = bun2nix.packages.${pkgs.stdenv.hostPlatform.system}.default;
          version = (lib.importTOML ./app/src-tauri/Cargo.toml).package.version;

          # The page the app shows: Svelte and TypeScript, built by Vite,
          # with the packages of app/bun.nix (made from bun.lock by
          # .github/scripts/bun-nix.ts).
          frontend = pkgs.stdenv.mkDerivation {
            pname = "hermetic-app-frontend";
            inherit version;
            src = fs.toSource {
              root = ./app;
              fileset = fs.difference ./app (fs.unions [ ./app/src-tauri ./app/bun.nix ]);
            };
            nativeBuildInputs = [ b2n.hook pkgs.bun ];
            bunDeps = b2n.fetchBunDeps { bunNix = ./app/bun.nix; };
            buildPhase = ''
              runHook preBuild
              bun run build
              runHook postBuild
            '';
            installPhase = ''
              runHook preInstall
              cp -r dist $out
              runHook postInstall
            '';
          };

          # The app's Rust crate and the engine it uses by path (the crate
          # at the top of this repository).
          common = {
            pname = "hermetic-app";
            inherit version;
            src = fs.toSource {
              root = ./.;
              fileset = fs.unions [
                ./Cargo.toml ./Cargo.lock ./src ./samples ./app/src-tauri
                # The handbook's pages, compiled into the engine.
                ./README.md ./COPYING.md ./SECURITY.md ./PRINCIPLES.md ./ROADMAP.md ./THIRD_PARTY.md ./docs
              ];
            };
            cargoToml = ./app/src-tauri/Cargo.toml;
            cargoLock = ./app/src-tauri/Cargo.lock;
            postUnpack = ''
              cd $sourceRoot/app/src-tauri
              sourceRoot="."
            '';
            strictDeps = true;
            # What `cargo tauri build` turns on: the page comes from
            # inside the program, not from a development server.
            cargoExtraArgs = "--locked --features tauri/custom-protocol";
            # The app's tests run in CI; here it is only built.
            doCheck = false;
            nativeBuildInputs = with pkgs; [ pkg-config wrapGAppsHook3 gobject-introspection copyDesktopItems ];
            buildInputs = with pkgs; [
              at-spi2-atk atkmm cairo gdk-pixbuf glib glib-networking gtk3 harfbuzz
              librsvg libsoup_3 pango webkitgtk_4_1 openssl
            ];
            SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
          };
          cargoArtifacts = craneLib.buildDepsOnly common;
        in
        craneLib.buildPackage (common // {
          inherit cargoArtifacts;
          # tauri.conf.json's frontendDist: read as the program compiles.
          preBuild = ''
            cp -r ${frontend} ../dist
          '';
          passthru = { inherit frontend; };
          desktopItems = [
            (pkgs.makeDesktopItem {
              name = "hermetic";
              desktopName = "Hermetic";
              comment = "API and webhook testing";
              exec = "hermetic-app";
              icon = "hermetic";
              categories = [ "Development" ];
            })
          ];
          postInstall = ''
            # Tauri also builds the app as libraries (for phones): not needed here.
            rm -rf $out/lib
            install -Dm644 icons/32x32.png $out/share/icons/hicolor/32x32/apps/hermetic.png
            install -Dm644 icons/128x128.png $out/share/icons/hicolor/128x128/apps/hermetic.png
            install -Dm644 icons/128x128@2x.png $out/share/icons/hicolor/256x256/apps/hermetic.png
          '';
          meta = {
            description = "Hermetic desktop app: API and webhook testing";
            homepage = "https://toggleminds.com/hermetic/";
            license = lib.licenses.asl20;
            mainProgram = "hermetic-app";
            platforms = lib.platforms.linux;
          };
        });

      # Fails when app/bun.nix wasn't made again after bun.lock changed.
      bunNixCurrent =
        pkgs:
        pkgs.runCommand "bun-nix-current" { nativeBuildInputs = [ pkgs.bun ]; } ''
          export HOME=$TMPDIR
          bun ${./.github/scripts/bun-nix.ts} ${./app/bun.lock} > bun.nix
          if ! diff -u ${./app/bun.nix} bun.nix; then
            echo "app/bun.nix is out of date. Run:"
            echo "  bun .github/scripts/bun-nix.ts app/bun.lock > app/bun.nix"
            exit 1
          fi
          touch $out
        '';
    in
    {
      packages = forAllSystems (pkgs: {
        default = (mkBuild pkgs).hermetic;
        app = mkApp pkgs;
      });

      checks = forAllSystems (pkgs: (mkBuild pkgs).checks // { bun-nix = bunNixCurrent pkgs; });

      devShells = forAllSystems (
        pkgs:
        let
          b = mkBuild pkgs;
        in
        {
          default = b.craneLib.devShell {
            checks = b.checks;
            packages = with pkgs; [ rust-analyzer cargo-nextest ];
            env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          };

          # The desktop app (app/): `nix develop .#app`, then in app/:
          # `bun install` once, and `cargo tauri dev`.
          app = pkgs.mkShell {
            packages = with pkgs; [
              cargo rustc clippy rustfmt rust-analyzer
              bun cargo-tauri pkg-config gobject-introspection
            ];
            buildInputs = with pkgs; [
              at-spi2-atk atkmm cairo gdk-pixbuf glib gtk3 harfbuzz
              librsvg libsoup_3 pango webkitgtk_4_1 openssl
            ];
            env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
            # The folder picker needs GTK's settings schemas, which a
            # non-NixOS system (like WSL's Ubuntu) can't give a Nix-built GTK.
            shellHook = ''
              export XDG_DATA_DIRS=${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:$XDG_DATA_DIRS
            '';
          };
        }
      );
    };
}
