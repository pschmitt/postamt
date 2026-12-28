//! postamt: a parcel counter for the neighbours.

mod api;
mod auth;
mod carrier;
mod config;
mod display;
mod recognise;
mod state;
mod store;
mod web;
mod webhook;

use std::path::PathBuf;

use anyhow::Context;
use axum::Router;
use clap::{Parser, Subcommand};
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::state::AppState;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Configuration file (TOML). Without one, the defaults apply.
    #[arg(short, long, env = "POSTAMT_CONFIG", global = true)]
    config: Option<PathBuf>,
    /// Log as JSON lines.
    #[arg(long, env = "POSTAMT_LOG_JSON", global = true)]
    log_json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (the default).
    Serve,
    /// Validate the configuration and exit.
    CheckConfig,
    /// Write the door display as PNG (or SVG with a .svg name) and exit.
    RenderDisplay {
        output: PathBuf,
        /// Bits per pixel: 1, 4 or 8 (default: the panel's, else 8).
        #[arg(long)]
        depth: Option<u8>,
        /// A named panel from [displays.<name>].
        #[arg(long)]
        panel: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("postamt=info,tower_http=info"));
    if cli.log_json {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let config = Config::load(cli.config.as_deref())?;
    match cli.command.unwrap_or(Command::Serve) {
        Command::CheckConfig => {
            config.display_token()?;
            config.webhook.resolve()?;
            println!("configuration ok");
            Ok(())
        }
        Command::RenderDisplay {
            output,
            depth,
            panel,
        } => render(config, &output, depth, panel.as_deref()).await,
        Command::Serve => serve(config).await,
    }
}

pub fn app(state: AppState, auth: Option<&std::sync::Arc<auth::Auth>>) -> Router {
    let routes = Router::new()
        .merge(api::router())
        .merge(web::router())
        .with_state(state);
    let routes = match auth {
        Some(auth) => auth.protect(routes),
        None => routes,
    };
    routes
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
}

async fn serve(config: Config) -> anyhow::Result<()> {
    let pool = store::open(&config.database).await?;
    let listen = config.listen.clone();
    let auth = match config.auth.clone() {
        Some(cfg) => Some(auth::Auth::new(cfg, &config.database)?),
        None => {
            tracing::warn!("no [auth] configured: the app is open to anyone who reaches it");
            None
        }
    };
    if let Some(postcode) = &config.tracking.postcode {
        carrier::set_postcode(postcode);
    }
    let state = AppState::new(pool, config)?;
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("binding {listen}"))?;
    tracing::info!(%listen, "postamt is open");
    axum::serve(listener, app(state, auth.as_ref()))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

async fn render(
    config: Config,
    output: &std::path::Path,
    depth: Option<u8>,
    panel: Option<&str>,
) -> anyhow::Result<()> {
    let (display, panel_depth) = config
        .panel(panel)
        .with_context(|| format!("no display {panel:?} in the configuration"))?;
    let pool = store::open(&config.database).await?;
    let tz = jiff::tz::TimeZone::get(&config.timezone)?;
    let groups = store::display_groups(&pool).await?;
    let last_change = store::last_change(&pool).await?;
    let svg = display::svg(&display::Page {
        config: &display,
        groups: &groups,
        last_change,
        now: jiff::Timestamp::now(),
        tz: &tz,
    });
    let bytes = if output.extension().is_some_and(|e| e == "svg") {
        svg.into_bytes()
    } else {
        let depth = display::Depth::parse(depth.or(panel_depth).or(Some(8)))
            .context("depth must be 1, 4 or 8")?;
        display::png(&svg, depth)?
    };
    std::fs::write(output, bytes).with_context(|| format!("writing {}", output.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    async fn test_app(token: Option<&str>) -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::load(None).unwrap();
        config.database = dir.path().join("t.sqlite3");
        if let Some(token) = token {
            let path = dir.path().join("token");
            std::fs::write(&path, token).unwrap();
            config.display.token_file = Some(path);
        }
        let pool = store::open(&config.database).await.unwrap();
        (dir, app(AppState::new(pool, config).unwrap(), None))
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, Vec<u8>) {
        let mut req = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(json) => {
                req = req.header("content-type", "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        (
            status,
            res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
    }

    #[tokio::test]
    async fn scan_receive_hand_out() {
        let (_dir, app) = test_app(None).await;
        let (s, body) = call(
            &app,
            "POST",
            "/api/classify",
            Some(serde_json::json!({ "codes": [{ "text": "%006315001234567890123101276", "count": 2 }, { "text": "x" }] })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["candidates"][0]["carrier"], "dpd");
        assert_eq!(v["candidates"][0]["tracking"], "01234567890123");

        let (s, body) = call(
            &app,
            "POST",
            "/api/neighbours",
            Some(serde_json::json!({ "name": "Müller" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let n: serde_json::Value = serde_json::from_slice(&body).unwrap();

        let parcel = serde_json::json!({ "tracking": "01234567890123", "carrier": "dpd", "neighbourId": n["id"] });
        let (s, body) = call(&app, "POST", "/api/parcels", Some(parcel.clone())).await;
        assert_eq!(s, StatusCode::CREATED);
        let p: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(p["neighbourName"], "Müller");
        let (s, _) = call(&app, "POST", "/api/parcels", Some(parcel)).await;
        assert_eq!(s, StatusCode::CONFLICT);

        let (s, body) = call(&app, "GET", "/display.svg", None).await;
        assert_eq!(s, StatusCode::OK);
        assert!(String::from_utf8(body).unwrap().contains("Müller"));

        let (s, _) = call(
            &app,
            "POST",
            &format!("/api/parcels/{}/hand-out", p["id"]),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let (_, body) = call(&app, "GET", "/api/overview", None).await;
        let o: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(o["parcels"].as_array().unwrap().len(), 0);
        let (_, body) = call(&app, "GET", "/api/ledger", None).await;
        let l: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(l.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn webhook_reports_parcel_changes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let receiver = Router::new().route(
            "/hook",
            axum::routing::post(
                move |axum::Json(v): axum::Json<serde_json::Value>| async move {
                    tx.send(v).unwrap();
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, receiver).await });

        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::load(None).unwrap();
        config.database = dir.path().join("t.sqlite3");
        config.webhook.url = Some(format!("http://{addr}/hook"));
        config.displays =
            toml::from_str("flur = { width = 800, height = 480, refresh = true }\nkeller = { width = 800, height = 480 }").unwrap();
        let pool = store::open(&config.database).await.unwrap();
        let app = app(AppState::new(pool, config).unwrap(), None);

        // A new neighbour has no parcels yet: no call.
        let neighbour = serde_json::json!({ "name": "Müller" });
        call(&app, "POST", "/api/neighbours", Some(neighbour)).await;
        let parcel = serde_json::json!({ "tracking": "01234567890123", "carrier": "dpd" });
        let (s, body) = call(&app, "POST", "/api/parcels", Some(parcel)).await;
        assert_eq!(s, StatusCode::CREATED);
        let p: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let uri = format!("/api/parcels/{}/hand-out", p["id"]);
        call(&app, "POST", &uri, None).await;

        for event in ["parcel.received", "parcel.handed_out"] {
            let got = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got, serde_json::json!({ "event": event, "id": p["id"] }));
        }

        let (_, body) = call(&app, "GET", "/api/overview", None).await;
        let o: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(o["display"]["panels"][0]["refresh"], true);
        assert_eq!(o["display"]["panels"][1]["refresh"], false);
        for panel in ["nope", "keller"] {
            let uri = format!("/api/display/{panel}/refresh");
            let (s, _) = call(&app, "POST", &uri, None).await;
            assert_eq!(s, StatusCode::NOT_FOUND);
        }
        let (s, _) = call(&app, "POST", "/api/display/flur/refresh", None).await;
        assert_eq!(s, StatusCode::ACCEPTED);
        // Delivered before the answer.
        assert_eq!(
            rx.try_recv().unwrap(),
            serde_json::json!({ "event": "display.refresh", "panel": "flur" })
        );
    }

    #[tokio::test]
    async fn no_display_refresh_without_a_webhook() {
        let (_dir, app) = test_app(None).await;
        let (s, _) = call(&app, "POST", "/api/display/flur/refresh", None).await;
        assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn display_token_is_enforced() {
        let (_dir, app) = test_app(Some("s3cret")).await;
        assert_eq!(
            call(&app, "GET", "/display.png", None).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (s, body) = call(&app, "GET", "/display.png?token=s3cret&depth=1", None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(&body[1..4], b"PNG");
        assert_eq!(
            call(&app, "GET", "/display.json?token=s3cret", None)
                .await
                .0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn sign_in_gates_the_app_but_not_the_display() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::load(Some(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/config.toml"
        ))))
        .unwrap();
        config.database = dir.path().join("t.sqlite3");
        let auth = auth::Auth::new(config.auth.clone().unwrap(), &config.database).unwrap();
        let pool = store::open(&config.database).await.unwrap();
        let app = app(AppState::new(pool, config).unwrap(), Some(&auth));

        let res = app
            .clone()
            .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(res.headers()["x-postamt-auth"], "login");

        let res = app
            .clone()
            .oneshot(
                Request::get("/")
                    .header("accept", "text/html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert!(
            res.headers()["location"]
                .to_str()
                .unwrap()
                .starts_with("/auth/oidc/login")
        );

        let res = app
            .clone()
            .oneshot(
                Request::get("/api/overview")
                    .header("x-postamt-anonymous", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        assert_eq!(
            call(&app, "GET", "/display.svg", None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "GET", "/manifest.webmanifest", None).await.0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn serves_the_app() {
        let (_dir, app) = test_app(None).await;
        let (s, body) = call(&app, "GET", "/", None).await;
        assert_eq!(s, StatusCode::OK);
        assert!(!String::from_utf8(body).unwrap().contains("__VERSION__"));
        assert_eq!(
            call(&app, "GET", "/nope", None).await.0,
            StatusCode::NOT_FOUND
        );
    }
}
