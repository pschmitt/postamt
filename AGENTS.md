# Repository guidelines

postamt is one Rust binary (axum, tokio, sqlx/SQLite, resvg, openidconnect)
with the web app built in.

- `src/`: `main.rs` (CLI, router), `api.rs` (JSON API), `store.rs` (SQLite),
  `carrier.rs` (tracking-number recognition), `display.rs` (door display SVG
  and PNG), `auth.rs` (OIDC sign-in), `web.rs` (embedded assets, display
  endpoints), `config.rs`, `state.rs`.
- `web/`: the PWA, plain ES modules without a build step. `i18n.js` holds
  every UI string in German and English; add both.
- `migrations/`: sqlx migrations, never edit an applied one.

## Rules

- No heavy builds on workstations: run cargo and `nix flake check` on a build
  host or let CI/Circus do it.
- Files the server embeds with `include_bytes!` (web assets, fonts, icons)
  are listed in `ASSETS` in `src/web.rs` and must be covered by the `fileset`
  in `nix/package.nix`. Text assets get `__VERSION__` replaced by the asset
  hash; use it for cache busting.
- Server JSON is camelCase; the TOML config is snake_case.
- The door display endpoints (`/display*`) are never behind the sign-in;
  they have their own token.
- Credentials are file paths in the config (`*_file`), never inline values,
  never logged, never in this repository.
- Nix: `nixfmt`, `statix check`, `deadnix`. Rust: `cargo fmt`,
  `cargo clippy --all-targets -- -D warnings`.
- README and docs follow the layout in `README.md`; update the Features list
  and the docs table with any feature change.
