{
  description = "codex-proxy-rs scaffold";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts = {
      url = "github:hercules-ci/flake-parts";
      inputs.nixpkgs-lib.follows = "nixpkgs";
    };
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # OpenSpec CLI and the `openspec-validate` check (jackpkgs.openspec). jackpkgs
    # deliberately keeps its own nixpkgs: its OpenSpec package is built and hashed
    # against it, and this flake's nixpkgs pin is what the Rust package builds with.
    jackpkgs = {
      url = "github:jmmaloney4/jackpkgs";
      # One flake-parts for both the host flake and the imported modules.
      inputs.flake-parts.follows = "flake-parts";
    };
    # The fleet's OpenSpec preset collection. `rev` of this input is the commit
    # `openspec/config.yaml` must pin (the check refuses when they differ).
    openspec-presets = {
      url = "github:room-of-requirement/openspec-presets";
      flake = false;
    };
  };

  outputs = inputs @ {
    self,
    flake-parts,
    fenix,
    ...
  }:
    flake-parts.lib.mkFlake {inherit inputs;} {
      # The systems jackpkgs publishes packages for. flake-utils' default list also
      # had x86_64-darwin, which nothing in the fleet runs and jackpkgs has no
      # package set for.
      systems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];

      imports = [
        inputs.jackpkgs.flakeModules.pkgs
        inputs.jackpkgs.flakeModules.shell
        inputs.jackpkgs.flakeModules.openspec
      ];

      # This flake keeps its own devShell. The shell module is imported only because
      # the openspec module writes one option of it (`jackpkgs.shell.inputsFrom`).
      jackpkgs.shell.enable = false;

      jackpkgs.openspec = {
        enable = true;
        presets."https://github.com/room-of-requirement/openspec-presets" = {
          src = inputs.openspec-presets;
          rev = inputs.openspec-presets.rev;
        };
      };

      perSystem = {
        system,
        pkgs,
        config,
        self',
        ...
      }: let
        toolchain = fenix.packages.${system}.stable.withComponents [
          "cargo"
          "clippy"
          "rust-src"
          "rustc"
          "rustfmt"
        ];
        rustAnalyzer = fenix.packages.${system}.rust-analyzer;
        rustPlatform = pkgs.makeRustPlatform {
          cargo = toolchain;
          rustc = toolchain;
        };
      in {
        devShells.default = pkgs.mkShell {
          packages = [
            toolchain
            rustAnalyzer
            pkgs.cargo-nextest
            config.jackpkgs.openspec.package
          ];

          RUST_SRC_PATH = "${toolchain}/lib/rustlib/src/rust/library";
        };

        # `nix run .#openspec -- validate --all --strict` without entering the shell.
        packages.openspec = config.jackpkgs.openspec.package;

        packages.default = rustPlatform.buildRustPackage {
          pname = "codex-proxy";
          version = "0.1.0";
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # Tests run via cargo-nextest in the devshell; the sandbox build
          # skips them (network-bound integration tests bind localhost).
          doCheck = false;
          meta.mainProgram = "codex-proxy";
        };

        checks.build = self'.packages.default;
      };
    };
}
