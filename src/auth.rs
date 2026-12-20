//! Native OpenID Connect sign-in (e.g. Kanidm).
//!
//! With `[auth]` configured, everything except the health check, the sign-in
//! routes, the PWA bootstrap files and the door display (which has its own
//! token) needs a session cookie. The cookie comes from an authorization
//! code flow with PKCE (S256), `state` and `nonce`, and is signed with
//! HMAC-SHA256 under a key kept on disk, so sessions survive restarts.
//!
//! A login in flight (nonce, PKCE verifier, return path, redirect URI) stays
//! in memory under the random `state`, bound to the browser by a short-lived
//! cookie. The redirect URI is only ever built from a host in
//! `allowed_hosts`.
//!
//! `trusted_anonymous_header`: a header the reverse proxy sets (and always
//! overwrites) for clients that need no sign-in, such as the home LAN. Only
//! use it when postamt listens on loopback behind that proxy.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::reqwest;
use openidconnect::url::{Url, form_urlencoded};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

pub const LOGIN_PATH: &str = "/auth/oidc/login";
pub const CALLBACK_PATH: &str = "/auth/oidc/callback";
pub const LOGOUT_PATH: &str = "/auth/oidc/logout";
pub const ME_PATH: &str = "/auth/me";
const SESSION_COOKIE: &str = "postamt_session";
const BINDING_COOKIE: &str = "postamt_oidc";
const PENDING_TTL: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 500;
const PROVIDER_TTL: Duration = Duration::from_secs(600);
/// Response header telling the web app to go to the sign-in.
pub const AUTH_HINT_HEADER: &str = "x-postamt-auth";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// Issuer URL (discovery at `<issuer>/.well-known/openid-configuration`).
    pub issuer_url: String,
    pub client_id: String,
    /// File holding the client secret; none for a public client (PKCE only).
    pub client_secret_file: Option<PathBuf>,
    /// Groups (short name or SPN) of which the user needs one; empty: anyone
    /// the provider lets through.
    #[serde(default)]
    pub allowed_groups: Vec<String>,
    /// Scope that adds the groups claim (Kanidm: `groups` or `groups_name`).
    #[serde(default = "default_groups_scope")]
    pub groups_scope: String,
    /// Host names the app is served on; redirect URIs are built only for these.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Session signing key (created if missing). Default: next to the database.
    pub session_key_file: Option<PathBuf>,
    #[serde(default = "default_session_ttl_hours")]
    pub session_ttl_hours: u64,
    /// Header set by the reverse proxy for clients that may skip the sign-in
    /// (value `1`).
    pub trusted_anonymous_header: Option<String>,
}

fn default_groups_scope() -> String {
    "groups".into()
}

fn default_session_ttl_hours() -> u64 {
    // A phone on the counter should not have to sign in every week.
    24 * 90
}

impl AuthConfig {
    pub fn validate(&self) -> Result<()> {
        if self.client_id.trim().is_empty() {
            bail!("auth.client_id is empty");
        }
        let issuer = Url::parse(&self.issuer_url).context("auth.issuer_url is invalid")?;
        let loopback = matches!(issuer.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if issuer.scheme() != "https" && !(loopback && issuer.scheme() == "http") {
            bail!("auth.issuer_url must be https");
        }
        Ok(())
    }
}

struct Provider {
    metadata: CoreProviderMetadata,
    end_session_endpoint: Option<String>,
    fetched: Instant,
}

struct Pending {
    nonce: Nonce,
    verifier: PkceCodeVerifier,
    return_to: String,
    redirect_uri: String,
    binding: String,
    started: Instant,
}

#[derive(Debug, Serialize, Deserialize)]
struct Session {
    sub: String,
    name: String,
    /// Expiry, seconds since the epoch.
    exp: u64,
}

pub struct Auth {
    cfg: AuthConfig,
    client_secret: Option<String>,
    session_key: Vec<u8>,
    session_ttl: Duration,
    anonymous_header: Option<header::HeaderName>,
    http: reqwest::Client,
    provider: tokio::sync::Mutex<Option<Arc<Provider>>>,
    pending: Mutex<HashMap<String, Pending>>,
}

macro_rules! client {
    ($self:expr, $provider:expr, $redirect:expr) => {
        CoreClient::from_provider_metadata(
            $provider.metadata.clone(),
            ClientId::new($self.cfg.client_id.clone()),
            $self.client_secret.clone().map(ClientSecret::new),
        )
        .set_redirect_uri(RedirectUrl::new($redirect.to_string()).map_err(|e| e.to_string())?)
    };
}

impl Auth {
    pub fn new(cfg: AuthConfig, database: &Path) -> Result<Arc<Self>> {
        cfg.validate()?;
        let client_secret = match &cfg.client_secret_file {
            Some(path) => {
                let s = std::fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?
                    .trim()
                    .to_owned();
                if s.is_empty() {
                    bail!("{} is empty", path.display());
                }
                Some(s)
            }
            None => None,
        };
        let key_path = cfg
            .session_key_file
            .clone()
            .unwrap_or_else(|| database.with_file_name("session.key"));
        let session_key = load_or_create_key(&key_path)?;
        let anonymous_header = cfg
            .trusted_anonymous_header
            .as_deref()
            .map(|h| header::HeaderName::from_bytes(h.trim().to_ascii_lowercase().as_bytes()))
            .transpose()
            .context("auth.trusted_anonymous_header is not a header name")?;
        // No redirects: discovery and token endpoints must answer themselves.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .context("building the OIDC HTTP client")?;
        info!(issuer = %cfg.issuer_url, client_id = %cfg.client_id, "OIDC sign-in enabled");
        Ok(Arc::new(Self {
            session_ttl: Duration::from_secs(cfg.session_ttl_hours.max(1) * 3600),
            cfg,
            client_secret,
            session_key,
            anonymous_header,
            http,
            provider: tokio::sync::Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
        }))
    }

    /// Wraps `app`: every route outside the public set needs a session.
    pub fn protect(self: &Arc<Self>, app: Router) -> Router {
        let routes = Router::new()
            .route(LOGIN_PATH, get(login))
            .route(CALLBACK_PATH, get(callback))
            .route(LOGOUT_PATH, get(logout))
            .route(ME_PATH, get(me))
            .with_state(self.clone());
        app.merge(routes)
            .layer(middleware::from_fn_with_state(self.clone(), require_auth))
    }

    async fn provider(&self, force: bool) -> Result<Arc<Provider>, String> {
        let mut slot = self.provider.lock().await;
        if let Some(p) = slot.as_ref() {
            let age = p.fetched.elapsed();
            if age < PROVIDER_TTL && !(force && age > Duration::from_secs(30)) {
                return Ok(p.clone());
            }
        }
        let issuer = IssuerUrl::new(self.cfg.issuer_url.clone()).map_err(|e| e.to_string())?;
        let metadata = CoreProviderMetadata::discover_async(issuer, &self.http)
            .await
            .map_err(|e| format!("OIDC discovery failed: {e}"))?;
        let end_session_endpoint = self.end_session_endpoint().await;
        let p = Arc::new(Provider {
            metadata,
            end_session_endpoint,
            fetched: Instant::now(),
        });
        *slot = Some(p.clone());
        Ok(p)
    }

    async fn end_session_endpoint(&self) -> Option<String> {
        let url = format!(
            "{}/.well-known/openid-configuration",
            self.cfg.issuer_url.trim_end_matches('/')
        );
        let body = self.http.get(url).send().await.ok()?.bytes().await.ok()?;
        let doc: serde_json::Value = serde_json::from_slice(&body).ok()?;
        let endpoint = doc.get("end_session_endpoint")?.as_str()?;
        let parsed = Url::parse(endpoint).ok()?;
        (parsed.scheme() == "https").then(|| endpoint.to_owned())
    }

    async fn begin(
        &self,
        redirect_uri: &str,
        return_to: String,
    ) -> Result<(String, String), String> {
        let provider = self.provider(false).await?;
        let client = client!(self, provider, redirect_uri);
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .set_pkce_challenge(challenge)
            .add_scope(Scope::new("profile".into()));
        if !self.cfg.allowed_groups.is_empty() {
            request = request.add_scope(Scope::new(self.cfg.groups_scope.clone()));
        }
        let (url, state, nonce) = request.url();
        let binding = CsrfToken::new_random().secret().clone();
        let mut pending = self.pending.lock().map_err(|e| e.to_string())?;
        pending.retain(|_, p| p.started.elapsed() < PENDING_TTL);
        if pending.len() >= MAX_PENDING
            && let Some(oldest) = pending
                .iter()
                .min_by_key(|(_, p)| p.started)
                .map(|(k, _)| k.clone())
        {
            pending.remove(&oldest);
        }
        pending.insert(
            state.secret().clone(),
            Pending {
                nonce,
                verifier,
                return_to,
                redirect_uri: redirect_uri.to_owned(),
                binding: binding.clone(),
                started: Instant::now(),
            },
        );
        Ok((url.to_string(), binding))
    }

    fn take_pending(&self, state: &str) -> Option<Pending> {
        let mut pending = self.pending.lock().ok()?;
        let p = pending.remove(state)?;
        (p.started.elapsed() < PENDING_TTL).then_some(p)
    }

    /// Exchanges the code and verifies the ID token: subject, name, groups.
    async fn finish(
        &self,
        provider: &Provider,
        pending: &Pending,
        code: &str,
    ) -> Result<(String, String, Vec<String>), String> {
        let client = client!(self, provider, pending.redirect_uri);
        let verifier = PkceCodeVerifier::new(pending.verifier.secret().clone());
        let response = client
            .exchange_code(AuthorizationCode::new(code.to_owned()))
            .map_err(|e| e.to_string())?
            .set_pkce_verifier(verifier)
            .request_async(&self.http)
            .await
            .map_err(|e| format!("token request failed: {e}"))?;
        let id_token = response.id_token().ok_or("the provider sent no ID token")?;
        let claims = id_token
            .claims(&client.id_token_verifier(), &pending.nonce)
            .map_err(|e| format!("ID token rejected: {e}"))?;
        let subject = claims.subject().as_str().to_owned();
        let name = claims
            .name()
            .and_then(|n| n.get(None))
            .map(|n| n.as_str().to_owned())
            .or_else(|| claims.preferred_username().map(|u| u.as_str().to_owned()))
            .unwrap_or_else(|| subject.clone());
        // The signature was verified above; groups are an extra claim.
        let groups = serde_json::to_value(id_token)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .and_then(|jwt| groups_of_jwt(&jwt))
            .unwrap_or_default();
        Ok((subject, name, groups))
    }

    fn redirect_uri(&self, headers: &HeaderMap) -> Option<String> {
        let host = request_host(&self.cfg.allowed_hosts, headers)?;
        let scheme = if forwarded_https(headers) {
            "https"
        } else {
            "http"
        };
        Some(format!("{scheme}://{host}{CALLBACK_PATH}"))
    }

    fn issue_session(&self, sub: String, name: String) -> Option<String> {
        let exp = now() + self.session_ttl.as_secs();
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&Session { sub, name, exp }).ok()?);
        let sig = URL_SAFE_NO_PAD.encode(hmac_sha256(&self.session_key, payload.as_bytes()));
        Some(format!("{payload}.{sig}"))
    }

    fn session(&self, headers: &HeaderMap) -> Option<Session> {
        let value = cookie_value(headers, SESSION_COOKIE)?;
        let (payload, sig) = value.split_once('.')?;
        let sig = URL_SAFE_NO_PAD.decode(sig).ok()?;
        if !constant_eq(&sig, &hmac_sha256(&self.session_key, payload.as_bytes())) {
            return None;
        }
        let session: Session =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        (session.exp > now()).then_some(session)
    }

    fn anonymous(&self, headers: &HeaderMap) -> bool {
        self.anonymous_header
            .as_ref()
            .and_then(|h| headers.get(h))
            .is_some_and(|v| v.as_bytes() == b"1")
    }
}

/// What a browser may load before it has a session, and the door display
/// (checked by its own token).
fn is_public(path: &str) -> bool {
    matches!(
        path,
        "/healthz"
            | "/manifest.webmanifest"
            | "/sw.js"
            | "/display"
            | "/display.png"
            | "/display.svg"
            | "/display.json"
    ) || path.starts_with("/icons/")
        || path.starts_with("/auth/oidc/")
        // Named panels: /display/<name>[.png|.svg|.json].
        || path.strip_prefix("/display/").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        })
}

async fn require_auth(State(auth): State<Arc<Auth>>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let headers = req.headers();
    if is_public(path) || auth.anonymous(headers) || auth.session(headers).is_some() {
        return next.run(req).await;
    }
    let wants_html = req.method() == Method::GET
        && !path.starts_with("/api/")
        && headers
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.contains("text/html"));
    if wants_html {
        let return_to = req.uri().path_and_query().map_or("/", |pq| pq.as_str());
        let target = format!(
            "{LOGIN_PATH}?return={}",
            form_urlencoded::byte_serialize(return_to.as_bytes()).collect::<String>()
        );
        return redirect(&target, []);
    }
    let mut res = (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({ "error": "sign-in required" })),
    )
        .into_response();
    res.headers_mut()
        .insert(AUTH_HINT_HEADER, HeaderValue::from_static("login"));
    res
}

async fn login(
    State(auth): State<Arc<Auth>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let return_to = sanitize_return(query.get("return").map_or("/", String::as_str));
    if auth.session(&headers).is_some() {
        return redirect(&return_to, []);
    }
    let Some(redirect_uri) = auth.redirect_uri(&headers) else {
        return error_page(
            StatusCode::FORBIDDEN,
            "Von dieser Adresse aus ist keine Anmeldung möglich.",
        );
    };
    match auth.begin(&redirect_uri, return_to).await {
        Ok((url, binding)) => {
            let cookie = format!(
                "{BINDING_COOKIE}={binding}; Max-Age={}; Path={CALLBACK_PATH}; HttpOnly; SameSite=Lax{}",
                PENDING_TTL.as_secs(),
                secure_attr(&headers)
            );
            redirect(&url, [cookie])
        }
        Err(e) => {
            warn!("OIDC login could not start: {e}");
            error_page(
                StatusCode::BAD_GATEWAY,
                "Die Anmeldung ist gerade nicht erreichbar. Versuch es gleich noch einmal.",
            )
        }
    }
}

async fn callback(
    State(auth): State<Arc<Auth>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let invalid = || {
        error_page(
            StatusCode::BAD_REQUEST,
            "Die Anmeldung ist abgelaufen oder ungültig. Bitte noch einmal anmelden.",
        )
    };
    let Some(pending) = query.get("state").and_then(|s| auth.take_pending(s)) else {
        return invalid();
    };
    let bound = cookie_value(&headers, BINDING_COOKIE)
        .is_some_and(|b| constant_eq(b.as_bytes(), pending.binding.as_bytes()));
    if !bound || auth.redirect_uri(&headers).as_deref() != Some(pending.redirect_uri.as_str()) {
        return invalid();
    }
    let clear_binding = format!(
        "{BINDING_COOKIE}=; Max-Age=0; Path={CALLBACK_PATH}; HttpOnly; SameSite=Lax{}",
        secure_attr(&headers)
    );
    if let Some(e) = query.get("error") {
        warn!(error = %e, "the provider refused the sign-in");
        return error_page(StatusCode::FORBIDDEN, "Die Anmeldung wurde abgelehnt.");
    }
    let Some(code) = query.get("code") else {
        return invalid();
    };
    let mut result = match auth.provider(false).await {
        Ok(p) => auth.finish(&p, &pending, code).await,
        Err(e) => Err(e),
    };
    if result.is_err()
        && let Ok(p) = auth.provider(true).await
    {
        // Keys may have rotated: look again once.
        result = auth.finish(&p, &pending, code).await;
    }
    let (subject, name, groups) = match result {
        Ok(ok) => ok,
        Err(e) => {
            warn!("OIDC sign-in failed: {e}");
            return error_page(
                StatusCode::FORBIDDEN,
                "Die Anmeldung konnte nicht geprüft werden.",
            );
        }
    };
    if !group_allowed(&auth.cfg.allowed_groups, &groups) {
        info!(user = %name, "sign-in refused: not in an allowed group");
        return error_page(
            StatusCode::FORBIDDEN,
            "Dein Konto darf das Postamt nicht benutzen.",
        );
    }
    let Some(session) = auth.issue_session(subject, name.clone()) else {
        return error_page(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Die Sitzung konnte nicht angelegt werden.",
        );
    };
    info!(user = %name, "signed in");
    let cookie = format!(
        "{SESSION_COOKIE}={session}; Max-Age={}; Path=/; HttpOnly; SameSite=Lax{}",
        auth.session_ttl.as_secs(),
        secure_attr(&headers)
    );
    redirect(&pending.return_to, [cookie, clear_binding])
}

async fn logout(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    let cookie = format!(
        "{SESSION_COOKIE}=; Max-Age=0; Path=/; HttpOnly; SameSite=Lax{}",
        secure_attr(&headers)
    );
    let end_session = match auth.provider(false).await {
        Ok(p) => p.end_session_endpoint.clone(),
        Err(_) => None,
    };
    if let Some(mut url) = end_session.and_then(|e| Url::parse(&e).ok()) {
        url.query_pairs_mut()
            .append_pair("client_id", &auth.cfg.client_id);
        return redirect(url.as_str(), [cookie]);
    }
    redirect("/", [cookie])
}

async fn me(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    let body = match auth.session(&headers) {
        Some(s) => serde_json::json!({ "user": s.name, "logout": LOGOUT_PATH }),
        None => serde_json::json!({ "user": null, "anonymous": auth.anonymous(&headers) }),
    };
    axum::Json(body).into_response()
}

// ------------------------------------------------------------------ helpers

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn load_or_create_key(path: &Path) -> Result<Vec<u8>> {
    if let Ok(existing) = std::fs::read_to_string(path)
        && let Ok(key) = URL_SAFE_NO_PAD.decode(existing.trim())
        && key.len() >= 32
    {
        return Ok(key);
    }
    // Two random 32-byte tokens from the OIDC library's CSPRNG.
    let key: Vec<u8> = (0..2)
        .flat_map(|_| {
            URL_SAFE_NO_PAD
                .decode(CsrfToken::new_random_len(32).secret())
                .unwrap_or_default()
        })
        .collect();
    if key.len() < 32 {
        bail!("could not generate a session key");
    }
    write_private(path, URL_SAFE_NO_PAD.encode(&key).as_bytes())?;
    info!(path = %path.display(), "created a new session signing key");
    Ok(key)
}

fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("creating {}", tmp.display()))?;
    f.write_all(contents)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn redirect<const N: usize>(to: &str, cookies: [String; N]) -> Response {
    let mut res = (
        StatusCode::SEE_OTHER,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    for c in cookies {
        if let Ok(v) = HeaderValue::from_str(&c) {
            res.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    res
}

fn error_page(status: StatusCode, message: &str) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        format!(
            "<!doctype html><html lang=de><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>Postamt</title><body style=\"font:18px/1.5 system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1.25rem;color:#14213d\"><h1 style=\"font-size:1.6rem\">Anmeldung</h1><p>{}</p><p><a href=\"{LOGIN_PATH}\">Noch einmal anmelden</a></p>",
            html_escape(message)
        ),
    )
        .into_response()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn secure_attr(headers: &HeaderMap) -> &'static str {
    if forwarded_https(headers) {
        "; Secure"
    } else {
        ""
    }
}

fn forwarded_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("https"))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|part| {
            part.trim()
                .split_once('=')
                .filter(|(n, _)| *n == name)
                .map(|(_, v)| v.to_owned())
        })
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Only a same-origin relative path, and not the sign-in routes; else `/`.
fn sanitize_return(path: &str) -> String {
    let ok = path.starts_with('/')
        && !path.starts_with("//")
        && !path.starts_with("/\\")
        && path.len() <= 2048
        && !path.chars().any(|c| c.is_control() || c == '\\')
        && !path.starts_with("/auth/");
    if ok { path.to_owned() } else { "/".to_owned() }
}

/// The host the browser used (first `X-Forwarded-Host`, else `Host`), if allowed.
fn request_host<'a>(allowed: &[String], headers: &'a HeaderMap) -> Option<&'a str> {
    let ok = |h: &&str| {
        !h.is_empty()
            && !h.contains(['/', '\\', '@', ' '])
            && (allowed.is_empty() || allowed.iter().any(|a| a.eq_ignore_ascii_case(h)))
    };
    headers
        .get("x-forwarded-host")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(ok)
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(ok)
        })
}

fn groups_of_jwt(jwt: &str) -> Option<Vec<String>> {
    let payload = jwt.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    match claims.get("groups")? {
        serde_json::Value::Array(a) => Some(
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
        ),
        serde_json::Value::String(s) => Some(vec![s.clone()]),
        _ => None,
    }
}

/// Short names (`postamt-users`) match the SPN (`postamt-users@id.example`).
fn group_allowed(allowed: &[String], groups: &[String]) -> bool {
    if allowed.is_empty() {
        return true;
    }
    let short = |g: &str| g.split('@').next().unwrap_or(g).to_ascii_lowercase();
    allowed.iter().any(|a| {
        let a = a.trim();
        !a.is_empty()
            && groups.iter().any(|g| {
                let g = g.trim();
                a.eq_ignore_ascii_case(g)
                    || ((!a.contains('@') || !g.contains('@')) && short(a) == short(g))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231, test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn display_paths_are_public() {
        assert!(is_public("/display.png"));
        assert!(is_public("/display/flur.png"));
        assert!(is_public("/display/flur"));
        assert!(!is_public("/display/"));
        assert!(!is_public("/display/../api/overview"));
        assert!(!is_public("/api/display.png"));
    }

    #[test]
    fn return_paths_stay_local() {
        assert_eq!(sanitize_return("/#/scan"), "/#/scan");
        assert_eq!(sanitize_return("//evil.example"), "/");
        assert_eq!(sanitize_return("https://evil.example"), "/");
        assert_eq!(sanitize_return("/auth/oidc/login"), "/");
    }

    #[test]
    fn groups_match_short_names_and_spns() {
        let g = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(group_allowed(
            &g(&["postamt-users"]),
            &g(&["postamt-users@id.brkn.lol"])
        ));
        assert!(!group_allowed(&g(&["postamt-users"]), &g(&["admins"])));
        assert!(group_allowed(&[], &[]));
    }

    fn auth(dir: &Path) -> Arc<Auth> {
        Auth::new(
            AuthConfig {
                issuer_url: "https://id.example.org/oauth2/openid/postamt".into(),
                client_id: "postamt".into(),
                client_secret_file: None,
                allowed_groups: vec![],
                groups_scope: "groups".into(),
                allowed_hosts: vec!["postamt.example.org".into()],
                session_key_file: None,
                session_ttl_hours: 1,
                trusted_anonymous_header: Some("X-Postamt-Anonymous".into()),
            },
            &dir.join("db.sqlite3"),
        )
        .unwrap()
    }

    #[test]
    fn sessions_round_trip_and_reject_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let a = auth(dir.path());
        let cookie = a.issue_session("sub".into(), "Philipp".into()).unwrap();
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            format!("x=1; {SESSION_COOKIE}={cookie}").parse().unwrap(),
        );
        assert_eq!(a.session(&h).unwrap().name, "Philipp");
        let tampered = cookie.replacen('e', "f", 1);
        h.insert(
            header::COOKIE,
            format!("{SESSION_COOKIE}={tampered}").parse().unwrap(),
        );
        assert!(a.session(&h).is_none());
        // The key persists: a second instance accepts the first one's cookie.
        let b = auth(dir.path());
        h.insert(
            header::COOKIE,
            format!("{SESSION_COOKIE}={cookie}").parse().unwrap(),
        );
        assert!(b.session(&h).is_some());
    }

    #[test]
    fn anonymous_header_and_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let a = auth(dir.path());
        let mut h = HeaderMap::new();
        assert!(!a.anonymous(&h));
        h.insert("x-postamt-anonymous", HeaderValue::from_static("1"));
        assert!(a.anonymous(&h));
        h.insert(header::HOST, HeaderValue::from_static("evil.example"));
        assert!(a.redirect_uri(&h).is_none());
        h.insert(
            header::HOST,
            HeaderValue::from_static("postamt.example.org"),
        );
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert_eq!(
            a.redirect_uri(&h).unwrap(),
            "https://postamt.example.org/auth/oidc/callback"
        );
    }
}
