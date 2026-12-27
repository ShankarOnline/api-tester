{
  description = "api-tester: a hermetic API testing tool";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    { nixpkgs, crane, ... }:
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
          src = pkgs.lib.cleanSourceWith {
            src = craneLib.cleanCargoSource ./.;
            filter = path: _type: !(pkgs.lib.hasPrefix (toString ./app) path);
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
          api-tester = craneLib.buildPackage (common // { inherit cargoArtifacts; });
        in
        {
          inherit craneLib api-tester;
          checks = {
            inherit api-tester;
            clippy = craneLib.cargoClippy (common // {
              inherit cargoArtifacts;
              cargoClippyExtraArgs = "--all-targets -- --deny warnings";
            });
            fmt = craneLib.cargoFmt { inherit src; };
            test = craneLib.cargoNextest (common // { inherit cargoArtifacts; });
          };
        };
    in
    {
      packages = forAllSystems (pkgs: {
        default = (mkBuild pkgs).api-tester;
      });

      checks = forAllSystems (pkgs: (mkBuild pkgs).checks);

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
