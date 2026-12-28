//! JSON API for the web app (camelCase).

use std::convert::Infallible;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use crate::carrier::{self, Carrier, Classification};
use crate::state::AppState;
use crate::store::{self, Neighbour, NeighbourInput, Parcel, ParcelInput, StoreError};
use crate::webhook::Change;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/overview", get(overview))
        .route("/api/ledger", get(ledger))
        .route("/api/classify", post(classify))
        .route(
            "/api/recognise",
            post(recognise).layer(axum::extract::DefaultBodyLimit::max(8 << 20)),
        )
        .route("/api/parcels", post(receive))
        .route(
            "/api/parcels/{id}",
            put(update_parcel).delete(delete_parcel),
        )
        .route("/api/parcels/{id}/hand-out", post(hand_out))
        .route("/api/parcels/{id}/take-back", post(take_back))
        .route("/api/neighbours", get(neighbours).post(create_neighbour))
        .route(
            "/api/neighbours/{id}",
            put(update_neighbour).delete(archive_neighbour),
        )
        .route("/api/display/{panel}/refresh", post(refresh_display))
        .route("/api/events", get(events))
}

pub struct ApiError(StatusCode, serde_json::Value);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

impl From<StoreError> for ApiError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::Invalid(msg) => Self(StatusCode::BAD_REQUEST, json!({ "error": msg })),
            StoreError::NotFound => Self(StatusCode::NOT_FOUND, json!({ "error": "not found" })),
            StoreError::Duplicate(parcel) => Self(
                StatusCode::CONFLICT,
                json!({ "error": "duplicate", "parcel": parcel }),
            ),
            StoreError::Conflict(msg) => Self(StatusCode::CONFLICT, json!({ "error": msg })),
            StoreError::Db(err) => {
                tracing::error!(%err, "database error");
                Self(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": "database error" }),
                )
            }
        }
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    revision: u64,
    neighbours: Vec<Neighbour>,
    parcels: Vec<Parcel>,
    carriers: Vec<CarrierInfo>,
    display: DisplayInfo,
}

#[derive(Serialize)]
struct CarrierInfo {
    id: &'static str,
    name: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DisplayInfo {
    width: u32,
    height: u32,
    protected: bool,
    /// The named panels ([displays.<name>]).
    panels: Vec<PanelInfo>,
}

#[derive(Serialize)]
struct PanelInfo {
    name: String,
    width: u32,
    height: u32,
    depth: Option<u8>,
    /// It can be updated on request.
    refresh: bool,
}

async fn overview(State(state): State<AppState>) -> ApiResult<Overview> {
    let revision = state.revision();
    Ok(Json(Overview {
        revision,
        neighbours: store::neighbours(&state.pool).await?,
        parcels: store::in_stock(&state.pool).await?,
        carriers: Carrier::ALL
            .into_iter()
            .map(|c| CarrierInfo {
                id: c.as_str(),
                name: c.name(),
            })
            .collect(),
        display: DisplayInfo {
            width: state.config.display.width,
            height: state.config.display.height,
            protected: state.display_token.is_some(),
            panels: state
                .config
                .displays
                .iter()
                .map(|(name, p)| PanelInfo {
                    name: name.clone(),
                    width: p.width,
                    height: p.height,
                    depth: p.depth,
                    refresh: p.refresh && state.webhook.is_some(),
                })
                .collect(),
        },
    }))
}

#[derive(Deserialize)]
struct LedgerQuery {
    q: Option<String>,
    limit: Option<i64>,
}

async fn ledger(
    State(state): State<AppState>,
    Query(query): Query<LedgerQuery>,
) -> ApiResult<Vec<Parcel>> {
    let q = query.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    Ok(Json(store::ledger(&state.pool, q, limit).await?))
}

#[derive(Deserialize)]
struct ClassifyRequest {
    codes: Vec<SeenCode>,
}

#[derive(Deserialize)]
struct SeenCode {
    text: String,
    #[serde(default = "one")]
    count: u32,
}

fn one() -> u32 {
    1
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClassifyResponse {
    candidates: Vec<Classification>,
    /// The best candidate is already in stock.
    existing: Option<Parcel>,
}

async fn classify(
    State(state): State<AppState>,
    Json(request): Json<ClassifyRequest>,
) -> ApiResult<ClassifyResponse> {
    let mut candidates = carrier::best(
        request
            .codes
            .iter()
            .take(32)
            .map(|c| (c.text.as_str(), c.count)),
    );
    candidates.truncate(5);
    for code in request.codes.iter().take(32) {
        tracing::info!(raw = %code.text.escape_debug(), count = code.count, "code seen");
    }
    if let Some(best) = candidates.first() {
        tracing::info!(
            tracking = %best.tracking,
            carrier = best.carrier.as_str(),
            score = best.score,
            "classified"
        );
    }
    let existing = match candidates.first() {
        Some(best) => store::in_stock_by_tracking(&state.pool, &best.tracking).await?,
        None => None,
    };
    Ok(Json(ClassifyResponse {
        candidates,
        existing,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecogniseResponse {
    /// The recipient's name: as known from earlier parcels, else as read.
    name: Option<String>,
    /// The neighbour that name stands for, if any.
    neighbour_id: Option<i64>,
}

/// A photo of the label (JPEG or PNG): who is it for?
#[derive(Deserialize, Default)]
struct RecogniseQuery {
    /// The photo shows the name itself, not necessarily the address block
    /// (`?name=1`).
    #[serde(default)]
    name: Option<String>,
}

async fn recognise(
    State(state): State<AppState>,
    Query(query): Query<RecogniseQuery>,
    body: axum::body::Bytes,
) -> ApiResult<RecogniseResponse> {
    let ocr = &state.config.ocr;
    if !ocr.enable {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "label reading is off" }),
        ));
    }
    if body.is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            json!({ "error": "no image" }),
        ));
    }
    let text = crate::recognise::read_text(ocr, &body)
        .await
        .map_err(|err| {
            tracing::warn!(%err, "reading the label failed");
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({ "error": "label reading failed" }),
            )
        })?;
    let neighbours = store::neighbours(&state.pool).await?;
    let address = crate::recognise::Address {
        postcode: state.config.tracking.postcode.as_deref(),
        street: ocr.street.as_deref(),
    };
    let name_only = query.name.is_some_and(|v| v != "0" && v != "false");
    let read = if name_only {
        crate::recognise::any_name(&text, address)
    } else {
        crate::recognise::recipient_name(&text, address)
    };
    if ocr.keep_photos > 0 {
        let dir = state
            .config
            .database
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("ocr-photos");
        if let Err(err) = keep_photo(&dir, ocr.keep_photos, &body, &text, read.as_deref()) {
            tracing::warn!(%err, "keeping the label photo failed");
        }
    }
    // A name from the address block, recognised if seen before; without
    // one, any known name anywhere on the label.
    let known = match &read {
        Some(name) => crate::recognise::same_person(name, &neighbours),
        None => crate::recognise::best_match(&text, &neighbours)
            .and_then(|m| neighbours.iter().find(|n| n.id == m.neighbour_id)),
    };
    tracing::info!(
        words = text.split_whitespace().count(),
        name_found = read.is_some(),
        neighbour = ?known.map(|n| n.id),
        "label read"
    );
    Ok(Json(RecogniseResponse {
        name: known.map(|n| n.name.clone()).or(read),
        neighbour_id: known.map(|n| n.id),
    }))
}

/// For finding out why labels are not read: the photo, Tesseract's text
/// and the name found, the newest `keep` of each.
fn keep_photo(
    dir: &std::path::Path,
    keep: usize,
    photo: &[u8],
    text: &str,
    name: Option<&str>,
) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let stamp = jiff::Timestamp::now().as_millisecond();
    let ext = if photo.starts_with(b"\x89PNG") {
        "png"
    } else {
        "jpg"
    };
    for (file, bytes) in [
        (format!("{stamp}.{ext}"), photo.to_vec()),
        (
            format!("{stamp}.txt"),
            format!("name: {}\n---\n{text}", name.unwrap_or("-")).into_bytes(),
        ),
    ] {
        let path = dir.join(file);
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    let mut stamps: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".txt").map(str::to_owned))
        .collect();
    stamps.sort_by_key(|s| s.parse::<i64>().unwrap_or(0));
    let excess = stamps.len().saturating_sub(keep);
    for old in &stamps[..excess] {
        for ext in ["txt", "jpg", "png"] {
            let _ = std::fs::remove_file(dir.join(format!("{old}.{ext}")));
        }
    }
    Ok(())
}

async fn receive(
    State(state): State<AppState>,
    Json(input): Json<ParcelInput>,
) -> Result<(StatusCode, Json<Parcel>), ApiError> {
    let parcel = store::receive(&state.pool, input).await?;
    tracing::info!(id = parcel.id, carrier = %parcel.carrier, "parcel received");
    state.changed_with(Change::ParcelReceived, parcel.id).await;
    Ok((StatusCode::CREATED, Json(parcel)))
}

async fn update_parcel(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<ParcelInput>,
) -> ApiResult<Parcel> {
    let parcel = store::update_parcel(&state.pool, id, input).await?;
    state.changed_with(Change::ParcelUpdated, id).await;
    Ok(Json(parcel))
}

async fn delete_parcel(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    store::delete_parcel(&state.pool, id).await?;
    state.changed_with(Change::ParcelDeleted, id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
struct HandOutRequest {
    to: Option<String>,
}

async fn hand_out(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    body: Option<Json<HandOutRequest>>,
) -> ApiResult<Parcel> {
    let to = body.and_then(|Json(b)| b.to);
    let parcel = store::hand_out(&state.pool, id, to).await?;
    tracing::info!(id, "parcel handed out");
    state.changed_with(Change::ParcelHandedOut, id).await;
    Ok(Json(parcel))
}

async fn take_back(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Parcel> {
    let parcel = store::take_back(&state.pool, id).await?;
    state.changed_with(Change::ParcelTakenBack, id).await;
    Ok(Json(parcel))
}

async fn neighbours(State(state): State<AppState>) -> ApiResult<Vec<Neighbour>> {
    Ok(Json(store::neighbours(&state.pool).await?))
}

async fn create_neighbour(
    State(state): State<AppState>,
    Json(input): Json<NeighbourInput>,
) -> Result<(StatusCode, Json<Neighbour>), ApiError> {
    let neighbour = store::create_neighbour(&state.pool, input).await?;
    state.changed().await;
    Ok((StatusCode::CREATED, Json(neighbour)))
}

async fn update_neighbour(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<NeighbourInput>,
) -> ApiResult<Neighbour> {
    let neighbour = store::update_neighbour(&state.pool, id, input).await?;
    state.changed_with(Change::NeighbourUpdated, id).await;
    Ok(Json(neighbour))
}

async fn archive_neighbour(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    store::archive_neighbour(&state.pool, id).await?;
    state.changed_with(Change::NeighbourArchived, id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Have the webhook's receiver update a named panel now.
async fn refresh_display(
    State(state): State<AppState>,
    Path(panel): Path<String>,
) -> Result<StatusCode, ApiError> {
    let Some(webhook) = &state.webhook else {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "no webhook configured" }),
        ));
    };
    if !state.config.displays.get(&panel).is_some_and(|p| p.refresh) {
        return Err(StoreError::NotFound.into());
    }
    webhook.refresh(&panel).await.map_err(|err| {
        tracing::warn!(%err, panel, "asking for a display update failed");
        ApiError(
            StatusCode::BAD_GATEWAY,
            json!({ "error": "the webhook did not answer" }),
        )
    })?;
    tracing::info!(panel, "display update requested");
    Ok(StatusCode::ACCEPTED)
}

/// Server-sent events: `revision` whenever the stock changes.
async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let event = |revision: u64| {
        Ok(Event::default()
            .event("revision")
            .data(revision.to_string()))
    };
    let initial = tokio_stream::once(event(state.revision()));
    let updates = BroadcastStream::new(state.subscribe()).filter_map(move |r| r.ok().map(event));
    Sse::new(initial.chain(updates)).keep_alive(KeepAlive::default())
}
