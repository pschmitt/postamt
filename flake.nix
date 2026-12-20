{
  description = "postamt - a parcel counter for the neighbours, with an e-ink door display";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    # Dependency crates build as their own cached derivation (nix/package.nix).
    crane.url = "github:ipetkov/crane";
    pre-commit-hooks = {
      url = "github:cachix/git-hooks.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      crane,
      pre-commit-hooks,
    }:
    let
      eachSystem = flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" ] (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          postamt = pkgs.callPackage ./nix/package.nix { craneLib = crane.mkLib pkgs; };
          # The optional label reader (ocr.engine = "rapidocr").
          postamt-rapidocr = pkgs.writers.writePython3Bin "postamt-rapidocr" {
            libraries = with pkgs.python3Packages; [
              onnxruntime
              rapidocr
            ];
            flakeIgnore = [ "E501" ];
          } ./ocr/rapidocr-server.py;

          pre-commit-check = pre-commit-hooks.lib.${system}.run {
            src = ./.;
            hooks = {
              nixfmt.enable = true;
              statix.enable = true;
              deadnix.enable = true;
              rustfmt.enable = true;
            };
          };
        in
        {
          packages = {
            default = postamt.package;
            postamt = postamt.package;
            inherit postamt-rapidocr;
          };

          apps.default = {
            type = "app";
            program = "${postamt.package}/bin/postamt";
            meta.description = "Run the postamt server";
          };

          devShells.default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              cargo-audit
              clippy
              just
              nixfmt
              resvg
              rust-analyzer
              rustc
              rustfmt
              sqlite
              statix
            ];
            inherit (pre-commit-check) shellHook;
          };

          checks = {
            build = postamt.package;
            inherit pre-commit-check;
          }
          // postamt.checks
          # The module test needs KVM; it runs on the x86_64 lane only.
          // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
            module = import ./nix/tests/module.nix {
              inherit pkgs;
              module = self.nixosModules.default;
            };
          };
        }
      );
    in
    eachSystem
    // {
      # Circus builds these (x86_64 and native aarch64 jobsets). The KVM
      # module test is excluded from aarch64.
      hydraJobs = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: {
        packages = self.packages.${system};
        checks = builtins.removeAttrs self.checks.${system} [ "module" ];
      });

      nixosModules.default = import ./nix/module.nix { inherit self; };
      nixosModules.postamt = self.nixosModules.default;
    };
}
