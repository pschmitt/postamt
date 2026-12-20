# postamt, built with crane: the dependency crates are their own derivation
# (`cargoArtifacts`), so a change to our sources recompiles only this crate.
# fmt, Clippy and tests are separate checks on the same artifacts.
{
  lib,
  craneLib,
}:

let
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src
      ../migrations
      ../examples
      ../web
      ../assets/fonts
    ];
  };

  commonArgs = {
    inherit src;
    pname = "postamt";
    version = (lib.importTOML ../Cargo.toml).package.version;
    strictDeps = true;
  };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;

  package = craneLib.buildPackage (
    commonArgs
    // {
      inherit cargoArtifacts;
      doCheck = false;
      meta = {
        description = "A parcel counter for the neighbours, with an e-ink door display";
        homepage = "https://github.com/pschmitt/postamt";
        license = lib.licenses.gpl3Only;
        mainProgram = "postamt";
        platforms = lib.platforms.linux;
      };
    }
  );
in
{
  inherit package cargoArtifacts;

  checks = {
    rust-fmt = craneLib.cargoFmt { inherit src; };
    rust-clippy = craneLib.cargoClippy (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoClippyExtraArgs = "--all-targets -- -D warnings";
      }
    );
    rust-test = craneLib.cargoTest (commonArgs // { inherit cargoArtifacts; });
  };
}
