//! The embedded web app and the door display endpoints.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::config::DisplayConfig;
use crate::display::{self, Depth, Page};
use crate::state::AppState;
use crate::store;

struct Asset {
    path: &'static str,
    mime: &'static str,
    bytes: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $file:literal, $mime:literal) => {
        Asset {
            path: $path,
            mime: $mime,
            bytes: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $file)),
        }
    };
}

const ASSETS: &[Asset] = &[
    asset!("/", "web/index.html", "text/html; charset=utf-8"),
    asset!("/app.css", "web/app.css", "text/css; charset=utf-8"),
    asset!("/app.js", "web/app.js", "text/javascript; charset=utf-8"),
    asset!(
        "/scanner.js",
        "web/scanner.js",
        "text/javascript; charset=utf-8"
    ),
    asset!(
        "/reader-worker.js",
        "web/reader-worker.js",
        "text/javascript; charset=utf-8"
    ),
    asset!("/i18n.js", "web/i18n.js", "text/javascript; charset=utf-8"),
    asset!("/sw.js", "web/sw.js", "text/javascript; charset=utf-8"),
    asset!(
        "/manifest.webmanifest",
        "web/manifest.webmanifest",
        "application/manifest+json"
    ),
    asset!("/icons/icon.svg", "web/icons/icon.svg", "image/svg+xml"),
    asset!("/icons/icon-192.png", "web/icons/icon-192.png", "image/png"),
    asset!("/icons/icon-512.png", "web/icons/icon-512.png", "image/png"),
    asset!(
        "/icons/maskable-512.png",
        "web/icons/maskable-512.png",
        "image/png"
    ),
    asset!(
        "/icons/apple-touch-icon.png",
        "web/icons/apple-touch-icon.png",
        "image/png"
    ),
    asset!(
        "/fonts/Barlow-Regular.ttf",
        "assets/fonts/Barlow-Regular.ttf",
        "font/ttf"
    ),
    asset!(
        "/fonts/Barlow-Medium.ttf",
        "assets/fonts/Barlow-Medium.ttf",
        "font/ttf"
    ),
    asset!(
        "/fonts/Barlow-SemiBold.ttf",
        "assets/fonts/Barlow-SemiBold.ttf",
        "font/ttf"
    ),
    asset!(
        "/fonts/BarlowCondensed-SemiBold.ttf",
        "assets/fonts/BarlowCondensed-SemiBold.ttf",
        "font/ttf"
    ),
    asset!(
        "/fonts/BarlowCondensed-Bold.ttf",
        "assets/fonts/BarlowCondensed-Bold.ttf",
        "font/ttf"
    ),
    asset!(
        "/vendor/barcode-detector/ponyfill.js",
        "web/vendor/barcode-detector/ponyfill.js",
        "text/javascript; charset=utf-8"
    ),
    asset!(
        "/vendor/barcode-detector/zxing_reader.wasm",
        "web/vendor/barcode-detector/zxing_reader.wasm",
        "application/wasm"
    ),
];

struct Served {
    mime: &'static str,
    body: Vec<u8>,
}

/// Assets by path, with `__VERSION__` replaced in text files, plus the version.
fn served() -> &'static (HashMap<&'static str, Served>, String) {
    static SERVED: OnceLock<(HashMap<&'static str, Served>, String)> = OnceLock::new();
    SERVED.get_or_init(|| {
        let mut hash = Sha256::new();
        for a in ASSETS {
            hash.update(a.path.as_bytes());
            hash.update(a.bytes);
        }
        let version: String = hash
            .finalize()
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect();
        let map = ASSETS
            .iter()
            .map(|a| {
                let body = if a.mime.starts_with("text/") {
                    String::from_utf8_lossy(a.bytes)
                        .replace("__VERSION__", &version)
                        .into_bytes()
                } else {
                    a.bytes.to_vec()
                };
                (a.path, Served { mime: a.mime, body })
            })
            .collect();
        (map, version)
    })
}

const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; worker-src 'self' blob:; \
    frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/display", get(display_page))
        .route("/display.svg", get(display_svg))
        .route("/display.png", get(display_png))
        // The app's own preview: behind the app's authentication, no token.
        .route("/api/display.png", get(preview_png))
        .route("/display.json", get(display_json))
        // Named panels ([displays.<name>]): /display/<name>[.png|.svg|.json].
        .route("/display/{file}", get(named_display))
        .fallback(get(asset))
}

async fn asset(uri: Uri, headers: HeaderMap) -> Response {
    let (map, version) = served();
    let path = match uri.path() {
        "/index.html" => "/",
        p => p,
    };
    // Client-side routes are hash-based; anything else unknown is a 404.
    let Some(file) = map.get(path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let etag = format!("\"{version}\"");
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let mut response = (
        [
            (header::CONTENT_TYPE, file.mime),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        file.body.clone(),
    )
        .into_response();
    let h = response.headers_mut();
    h.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).expect("hex etag"),
    );
    if file.mime.starts_with("text/html") {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        );
    }
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

#[derive(Deserialize)]
struct DisplayQuery {
    token: Option<String>,
    /// PNG bits per pixel: 1, 4 or 8.
    depth: Option<u8>,
    /// For the app's preview: a named panel.
    panel: Option<String>,
}

/// The page settings and default depth of a panel, or 404.
fn panel(state: &AppState, name: Option<&str>) -> Result<(DisplayConfig, Option<u8>), Response> {
    state
        .config
        .panel(name)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "no such display").into_response())
}

/// /display/<name>, /display/<name>.png, .svg or .json.
async fn named_display(
    State(state): State<AppState>,
    Path(file): Path<String>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authorised(&state, &query, &headers) {
        return r;
    }
    let (name, ext) = file.rsplit_once('.').unwrap_or((file.as_str(), ""));
    let (cfg, depth) = match panel(&state, Some(name)) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let depth = query.depth.or(depth);
    match ext {
        "png" => png_response(&state, &cfg, depth, &headers).await,
        "svg" => svg_response(&state, &cfg).await,
        "json" => json_response(&state, &cfg, depth).await,
        "" => page_response(&query, &cfg, &format!("/display/{name}.png")),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn authorised(state: &AppState, query: &DisplayQuery, headers: &HeaderMap) -> Result<(), Response> {
    let Some(expected) = &state.display_token else {
        return Ok(());
    };
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let given = query.token.as_deref().or(bearer).unwrap_or_default();
    // Compare digests: equal length and no early exit on the secret.
    if Sha256::digest(given.as_bytes()) == Sha256::digest(expected.as_bytes()) {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, "display token required").into_response())
    }
}

async fn render_svg(state: &AppState, cfg: &DisplayConfig) -> Result<String, Response> {
    render_with(state, cfg, display::svg).await
}

async fn render_with<T>(
    state: &AppState,
    cfg: &DisplayConfig,
    render: impl FnOnce(&Page) -> T,
) -> Result<T, Response> {
    let fail = |err: store::StoreError| {
        tracing::error!(%err, "reading the display data failed");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    };
    let groups = store::display_groups(&state.pool).await.map_err(fail)?;
    let last_change = store::last_change(&state.pool).await.map_err(fail)?;
    Ok(render(&Page {
        config: cfg,
        groups: &groups,
        last_change,
        now: jiff::Timestamp::now(),
        tz: &state.tz,
    }))
}

fn etag_of(svg: &str, depth: Depth) -> String {
    let digest = Sha256::digest(format!("{depth:?}{svg}").as_bytes());
    let hex: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

async fn display_svg(
    State(state): State<AppState>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authorised(&state, &query, &headers) {
        return r;
    }
    svg_response(&state, &state.config.display).await
}

async fn svg_response(state: &AppState, cfg: &DisplayConfig) -> Response {
    match render_svg(state, cfg).await {
        Ok(svg) => (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            svg,
        )
            .into_response(),
        Err(r) => r,
    }
}

async fn display_png(
    State(state): State<AppState>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authorised(&state, &query, &headers) {
        return r;
    }
    png_response(&state, &state.config.display, query.depth, &headers).await
}

async fn preview_png(
    State(state): State<AppState>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    let (cfg, depth) = match panel(&state, query.panel.as_deref()) {
        Ok(p) => p,
        Err(r) => return r,
    };
    png_response(&state, &cfg, query.depth.or(depth), &headers).await
}

async fn png_response(
    state: &AppState,
    cfg: &DisplayConfig,
    depth: Option<u8>,
    headers: &HeaderMap,
) -> Response {
    let Some(depth) = Depth::parse(depth) else {
        return (StatusCode::BAD_REQUEST, "depth must be 1, 4 or 8").into_response();
    };
    let svg = match render_svg(state, cfg).await {
        Ok(svg) => svg,
        Err(r) => return r,
    };
    let etag = etag_of(&svg, depth);
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let cached = state
        .png_cache
        .lock()
        .expect("png cache lock")
        .as_ref()
        .filter(|(key, _)| *key == etag)
        .map(|(_, png)| png.clone());
    let png = match cached {
        Some(png) => png,
        None => {
            let rendered = tokio::task::spawn_blocking(move || display::png(&svg, depth)).await;
            match rendered {
                Ok(Ok(png)) => {
                    let png = Arc::new(png);
                    *state.png_cache.lock().expect("png cache lock") =
                        Some((etag.clone(), png.clone()));
                    png
                }
                Ok(Err(err)) => {
                    tracing::error!(%err, "rendering the display failed");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(err) => {
                    tracing::error!(%err, "rendering task failed");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            }
        }
    };
    (
        [
            (header::CONTENT_TYPE, "image/png".to_owned()),
            (header::CACHE_CONTROL, "no-cache".to_owned()),
            (header::ETAG, etag),
        ],
        (*png).clone(),
    )
        .into_response()
}

/// For pollers such as Home Assistant: push the image when `etag` changes, or
/// `content` to leave out the updates for the date alone.
async fn display_json(
    State(state): State<AppState>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authorised(&state, &query, &headers) {
        return r;
    }
    json_response(&state, &state.config.display, query.depth).await
}

async fn json_response(state: &AppState, d: &DisplayConfig, depth: Option<u8>) -> Response {
    let Some(depth) = Depth::parse(depth) else {
        return (StatusCode::BAD_REQUEST, "depth must be 1, 4 or 8").into_response();
    };
    let rendered = render_with(state, d, |page| {
        (
            etag_of(&display::svg(page), depth),
            etag_of(&display::content_svg(page), depth),
            page.groups.iter().map(|g| g.count).sum::<i64>(),
            page.groups.len(),
        )
    });
    let (etag, content, parcels, recipients) = match rendered.await {
        Ok(r) => r,
        Err(r) => return r,
    };
    axum::Json(serde_json::json!({
        "etag": etag.trim_matches('"'),
        "content": content.trim_matches('"'),
        "width": d.width,
        "height": d.height,
        "parcels": parcels,
        "recipients": recipients,
    }))
    .into_response()
}

/// A full-screen page for e-reader browsers: the PNG, refreshed every minute.
async fn display_page(
    State(state): State<AppState>,
    Query(query): Query<DisplayQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authorised(&state, &query, &headers) {
        return r;
    }
    page_response(&query, &state.config.display, "/display.png")
}

fn page_response(query: &DisplayQuery, d: &DisplayConfig, image: &str) -> Response {
    let token = query
        .token
        .as_deref()
        .map(|t| format!("?token={}", url_encode(t)))
        .unwrap_or_default();
    Html(format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="refresh" content="60"><title>{title}</title><style>html,body{{margin:0;height:100%;background:#fff}}img{{display:block;width:100%;height:100%;object-fit:contain}}</style></head><body><img src="{image}{token}" alt=""></body></html>"#,
        title = d.title.replace(['<', '>', '&'], ""),
    ))
    .into_response()
}

fn url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
