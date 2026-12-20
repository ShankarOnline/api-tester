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
          src = craneLib.cleanCargoSource ./.;
          common = {
            inherit src;
            strictDeps = true;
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
        }
      );
    };
}
