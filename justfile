# postamt task runner. Heavy work (cargo, Nix builds) runs on a build host
# or CI, never on a workstation; see AGENTS.md.

default:
  @just --list

# Run the server with the example configuration's display settings
serve:
  cargo run -- serve

# Write the door display to door.png
door:
  cargo run -- render-display door.png

# Format Rust and Nix
fmt:
  cargo fmt
  nixfmt flake.nix nix/*.nix nix/tests/*.nix

# Lint like CI does
lint:
  cargo clippy --all-targets -- -D warnings
  statix check

# Run the tests
test:
  cargo test
