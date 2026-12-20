//! SQLite storage: neighbours and parcels.

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, FromRow, SqlitePool};

use crate::carrier::Carrier;

pub async fn open(path: &Path) -> anyhow::Result<SqlitePool> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let options = SqliteConnectOptions::from_str("sqlite:")?
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    sqlx::migrate!().run(&pool).await.context("migrating")?;
    Ok(pool)
}

/// Milliseconds since the epoch.
pub fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Neighbour {
    pub id: i64,
    pub name: String,
    pub door_label: Option<String>,
    pub unit: Option<String>,
    pub note: Option<String>,
    pub created_at: i64,
    /// Parcels waiting for this neighbour.
    pub in_stock: i64,
    /// When this neighbour last got a parcel; sorts the scan sheet.
    pub last_parcel_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeighbourInput {
    pub name: String,
    pub door_label: Option<String>,
    pub unit: Option<String>,
    pub note: Option<String>,
}

impl NeighbourInput {
    fn clean(self) -> std::result::Result<Self, &'static str> {
        let name = self.name.trim().to_owned();
        if name.is_empty() {
            return Err("name is required");
        }
        if name.chars().count() > 80 {
            return Err("name is too long");
        }
        Ok(Self {
            name,
            door_label: tidy(self.door_label, 40)?,
            unit: tidy(self.unit, 80)?,
            note: tidy(self.note, 500)?,
        })
    }
}

/// Trim; empty becomes None.
fn tidy(value: Option<String>, max: usize) -> std::result::Result<Option<String>, &'static str> {
    let value = value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    if value.as_ref().is_some_and(|v| v.chars().count() > max) {
        return Err("text is too long");
    }
    Ok(value)
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Parcel {
    pub id: i64,
    pub tracking: String,
    pub carrier: String,
    pub raw_code: Option<String>,
    pub neighbour_id: Option<i64>,
    pub neighbour_name: Option<String>,
    pub note: Option<String>,
    pub received_at: i64,
    pub handed_out_at: Option<i64>,
    pub handed_out_to: Option<String>,
    #[sqlx(skip)]
    pub tracking_url: Option<String>,
}

impl Parcel {
    fn with_url(mut self) -> Self {
        self.tracking_url = crate::carrier::tracking_link(&self.carrier, &self.tracking);
        self
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParcelInput {
    pub tracking: String,
    pub carrier: String,
    pub raw_code: Option<String>,
    pub neighbour_id: Option<i64>,
    /// Instead of `neighbour_id`: the recipient's name. A name seen before
    /// finds its neighbour, a new one creates it.
    #[serde(default)]
    pub recipient: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("not found")]
    NotFound,
    #[error("already in stock")]
    Duplicate(Box<Parcel>),
    #[error("{0}")]
    Conflict(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;

const NEIGHBOUR_SELECT: &str = "
    SELECT n.id, n.name, n.door_label, n.unit, n.note, n.created_at,
           (SELECT COUNT(*) FROM parcels p WHERE p.neighbour_id = n.id AND p.handed_out_at IS NULL) AS in_stock,
           (SELECT MAX(p.received_at) FROM parcels p WHERE p.neighbour_id = n.id) AS last_parcel_at
    FROM neighbours n";

const PARCEL_SELECT: &str = "
    SELECT p.id, p.tracking, p.carrier, p.raw_code, p.neighbour_id, n.name AS neighbour_name,
           p.note, p.received_at, p.handed_out_at, p.handed_out_to
    FROM parcels p LEFT JOIN neighbours n ON n.id = p.neighbour_id";

pub async fn neighbours(pool: &SqlitePool) -> Result<Vec<Neighbour>> {
    let sql =
        format!("{NEIGHBOUR_SELECT} WHERE n.archived_at IS NULL ORDER BY n.name COLLATE NOCASE");
    Ok(sqlx::query_as(AssertSqlSafe(sql)).fetch_all(pool).await?)
}

pub async fn neighbour(pool: &SqlitePool, id: i64) -> Result<Neighbour> {
    let sql = format!("{NEIGHBOUR_SELECT} WHERE n.id = ? AND n.archived_at IS NULL");
    sqlx::query_as(AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(StoreError::NotFound)
}

pub async fn create_neighbour(pool: &SqlitePool, input: NeighbourInput) -> Result<Neighbour> {
    let input = input.clean().map_err(StoreError::Invalid)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO neighbours (name, door_label, unit, note, created_at) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.name)
    .bind(&input.door_label)
    .bind(&input.unit)
    .bind(&input.note)
    .bind(now())
    .fetch_one(pool)
    .await?;
    neighbour(pool, id).await
}

pub async fn update_neighbour(
    pool: &SqlitePool,
    id: i64,
    input: NeighbourInput,
) -> Result<Neighbour> {
    let input = input.clean().map_err(StoreError::Invalid)?;
    let done = sqlx::query(
        "UPDATE neighbours SET name = ?, door_label = ?, unit = ?, note = ? WHERE id = ? AND archived_at IS NULL",
    )
    .bind(&input.name)
    .bind(&input.door_label)
    .bind(&input.unit)
    .bind(&input.note)
    .bind(id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    neighbour(pool, id).await
}

/// Neighbours are archived, not deleted: the ledger keeps their name.
pub async fn archive_neighbour(pool: &SqlitePool, id: i64) -> Result<()> {
    let n = neighbour(pool, id).await?;
    if n.in_stock > 0 {
        return Err(StoreError::Conflict(
            "hand out or reassign their parcels first",
        ));
    }
    sqlx::query("UPDATE neighbours SET archived_at = ? WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn in_stock(pool: &SqlitePool) -> Result<Vec<Parcel>> {
    let sql = format!("{PARCEL_SELECT} WHERE p.handed_out_at IS NULL ORDER BY p.received_at DESC");
    let rows: Vec<Parcel> = sqlx::query_as(AssertSqlSafe(sql)).fetch_all(pool).await?;
    Ok(rows.into_iter().map(Parcel::with_url).collect())
}

/// Handed-out parcels, newest first; `query` matches tracking, name or note.
pub async fn ledger(pool: &SqlitePool, query: Option<&str>, limit: i64) -> Result<Vec<Parcel>> {
    let sql = format!(
        "{PARCEL_SELECT} WHERE p.handed_out_at IS NOT NULL
           AND (?1 IS NULL OR p.tracking LIKE ?1 OR n.name LIKE ?1 OR p.note LIKE ?1
                OR p.handed_out_to LIKE ?1 OR CAST(p.id AS TEXT) = ?2)
         ORDER BY p.handed_out_at DESC LIMIT ?3"
    );
    let pattern = query.map(|q| format!("%{}%", q.trim()));
    let rows: Vec<Parcel> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(pattern)
        .bind(query.map(str::trim))
        .bind(limit)
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().map(Parcel::with_url).collect())
}

pub async fn parcel(pool: &SqlitePool, id: i64) -> Result<Parcel> {
    let sql = format!("{PARCEL_SELECT} WHERE p.id = ?");
    sqlx::query_as::<_, Parcel>(AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .map(Parcel::with_url)
        .ok_or(StoreError::NotFound)
}

pub async fn in_stock_by_tracking(pool: &SqlitePool, tracking: &str) -> Result<Option<Parcel>> {
    let sql = format!("{PARCEL_SELECT} WHERE p.tracking = ? AND p.handed_out_at IS NULL");
    Ok(sqlx::query_as::<_, Parcel>(AssertSqlSafe(sql))
        .bind(tracking)
        .fetch_optional(pool)
        .await?
        .map(Parcel::with_url))
}

struct CleanParcel {
    tracking: String,
    carrier: Carrier,
    note: Option<String>,
}

fn clean_parcel(input: &ParcelInput) -> Result<CleanParcel> {
    let tracking = crate::carrier::normalize(&input.tracking);
    if tracking.is_empty() {
        return Err(StoreError::Invalid("tracking number is required"));
    }
    if tracking.len() > 64 {
        return Err(StoreError::Invalid("tracking number is too long"));
    }
    let carrier = Carrier::parse(&input.carrier).ok_or(StoreError::Invalid("unknown carrier"))?;
    let note = tidy(input.note.clone(), 500).map_err(StoreError::Invalid)?;
    Ok(CleanParcel {
        tracking,
        carrier,
        note,
    })
}

/// The neighbour a parcel is for: the given id, or the one the recipient's
/// name stands for, created when the name is new.
async fn resolve_recipient(pool: &SqlitePool, input: &ParcelInput) -> Result<Option<i64>> {
    if let Some(id) = input.neighbour_id {
        neighbour(pool, id)
            .await
            .map_err(|_| StoreError::Invalid("unknown neighbour"))?;
        return Ok(Some(id));
    }
    let Some(name) = input
        .recipient
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    else {
        return Ok(None);
    };
    let known = neighbours(pool).await?;
    if let Some(n) = crate::recognise::same_person(name, &known) {
        return Ok(Some(n.id));
    }
    let created = create_neighbour(
        pool,
        NeighbourInput {
            name: name.to_owned(),
            door_label: None,
            unit: None,
            note: None,
        },
    )
    .await?;
    Ok(Some(created.id))
}

pub async fn receive(pool: &SqlitePool, input: ParcelInput) -> Result<Parcel> {
    let p = clean_parcel(&input)?;
    if let Some(existing) = in_stock_by_tracking(pool, &p.tracking).await? {
        return Err(StoreError::Duplicate(Box::new(existing)));
    }
    let neighbour_id = resolve_recipient(pool, &input).await?;
    let raw = input
        .raw_code
        .map(|r| r.chars().take(512).collect::<String>());
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO parcels (tracking, carrier, raw_code, neighbour_id, note, received_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&p.tracking)
    .bind(p.carrier.as_str())
    .bind(raw)
    .bind(neighbour_id)
    .bind(&p.note)
    .bind(now())
    .fetch_one(pool)
    .await?;
    parcel(pool, id).await
}

pub async fn update_parcel(pool: &SqlitePool, id: i64, input: ParcelInput) -> Result<Parcel> {
    let p = clean_parcel(&input)?;
    let neighbour_id = resolve_recipient(pool, &input).await?;
    let current = parcel(pool, id).await?;
    if current.handed_out_at.is_none()
        && let Some(other) = in_stock_by_tracking(pool, &p.tracking).await?
        && other.id != id
    {
        return Err(StoreError::Duplicate(Box::new(other)));
    }
    sqlx::query(
        "UPDATE parcels SET tracking = ?, carrier = ?, neighbour_id = ?, note = ? WHERE id = ?",
    )
    .bind(&p.tracking)
    .bind(p.carrier.as_str())
    .bind(neighbour_id)
    .bind(&p.note)
    .bind(id)
    .execute(pool)
    .await?;
    parcel(pool, id).await
}

pub async fn hand_out(pool: &SqlitePool, id: i64, to: Option<String>) -> Result<Parcel> {
    let to = tidy(to, 80).map_err(StoreError::Invalid)?;
    let done = sqlx::query(
        "UPDATE parcels SET handed_out_at = ?, handed_out_to = ? WHERE id = ? AND handed_out_at IS NULL",
    )
    .bind(now())
    .bind(to)
    .bind(id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        parcel(pool, id).await?;
        return Err(StoreError::Conflict("this parcel was already handed out"));
    }
    parcel(pool, id).await
}

/// Undo a hand-out: the parcel is back in stock.
pub async fn take_back(pool: &SqlitePool, id: i64) -> Result<Parcel> {
    let current = parcel(pool, id).await?;
    if current.handed_out_at.is_none() {
        return Ok(current);
    }
    if let Some(other) = in_stock_by_tracking(pool, &current.tracking).await? {
        return Err(StoreError::Duplicate(Box::new(other)));
    }
    sqlx::query("UPDATE parcels SET handed_out_at = NULL, handed_out_to = NULL WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    parcel(pool, id).await
}

pub async fn delete_parcel(pool: &SqlitePool, id: i64) -> Result<()> {
    let done = sqlx::query("DELETE FROM parcels WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    if done.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// One line on the door display: whose parcels are waiting.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct DisplayGroup {
    /// None: parcels without a recipient yet.
    pub label: Option<String>,
    pub count: i64,
    pub oldest: i64,
    /// Comma-separated carrier ids.
    pub carriers: String,
}

pub async fn display_groups(pool: &SqlitePool) -> Result<Vec<DisplayGroup>> {
    Ok(sqlx::query_as(
        "SELECT COALESCE(NULLIF(TRIM(n.door_label), ''), n.name) AS label,
                COUNT(*) AS count,
                MIN(p.received_at) AS oldest,
                GROUP_CONCAT(DISTINCT p.carrier) AS carriers
         FROM parcels p LEFT JOIN neighbours n ON n.id = p.neighbour_id
         WHERE p.handed_out_at IS NULL
         GROUP BY n.id
         ORDER BY label IS NULL, label COLLATE NOCASE",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn last_change(pool: &SqlitePool) -> Result<Option<i64>> {
    let value: Option<String> =
        sqlx::query_scalar("SELECT value FROM meta WHERE key = 'last_change'")
            .fetch_optional(pool)
            .await?;
    Ok(value.and_then(|v| v.parse().ok()))
}

pub async fn touch(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "INSERT INTO meta (key, value) VALUES ('last_change', ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(now().to_string())
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = open(&dir.path().join("t.sqlite3")).await.unwrap();
        (dir, pool)
    }

    fn input(tracking: &str, neighbour_id: Option<i64>) -> ParcelInput {
        ParcelInput {
            tracking: tracking.into(),
            carrier: "dhl".into(),
            raw_code: None,
            neighbour_id,
            recipient: None,
            note: None,
        }
    }

    #[tokio::test]
    async fn recipient_by_name() {
        let (_dir, pool) = pool().await;
        let named = |tracking: &str, name: &str| ParcelInput {
            recipient: Some(name.into()),
            ..input(tracking, None)
        };
        let a = receive(&pool, named("340434000001", "Aylin Kaya"))
            .await
            .unwrap();
        let b = receive(&pool, named("340434000002", "AYLIN KAYA"))
            .await
            .unwrap();
        let c = receive(&pool, named("340434000003", "Jonas Wagner"))
            .await
            .unwrap();
        let d = receive(&pool, named("340434000004", "  ")).await.unwrap();
        assert!(a.neighbour_id.is_some());
        assert_eq!(a.neighbour_id, b.neighbour_id);
        assert_ne!(a.neighbour_id, c.neighbour_id);
        assert_eq!(d.neighbour_id, None);
        assert_eq!(neighbours(&pool).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn receive_hand_out_take_back() {
        let (_dir, pool) = pool().await;
        let n = create_neighbour(
            &pool,
            NeighbourInput {
                name: " Familie Müller ".into(),
                door_label: Some("Müller".into()),
                unit: Some("".into()),
                note: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(n.name, "Familie Müller");
        assert_eq!(n.unit, None);

        let p = receive(&pool, input("3404 3411 2233", Some(n.id)))
            .await
            .unwrap();
        assert_eq!(p.tracking, "340434112233");
        assert!(p.tracking_url.is_some());
        assert!(matches!(
            receive(&pool, input("340434112233", None)).await,
            Err(StoreError::Duplicate(_))
        ));
        assert_eq!(neighbour(&pool, n.id).await.unwrap().in_stock, 1);

        let groups = display_groups(&pool).await.unwrap();
        assert_eq!(groups[0].label.as_deref(), Some("Müller"));
        assert!(matches!(
            archive_neighbour(&pool, n.id).await,
            Err(StoreError::Conflict(_))
        ));

        hand_out(&pool, p.id, None).await.unwrap();
        assert!(in_stock(&pool).await.unwrap().is_empty());
        assert_eq!(ledger(&pool, Some("Müller"), 10).await.unwrap().len(), 1);
        assert_eq!(
            ledger(&pool, Some(&p.id.to_string()), 10)
                .await
                .unwrap()
                .len(),
            1
        );

        // Scanned again while handed out: a new parcel, so taking the old one back clashes.
        let again = receive(&pool, input("340434112233", None)).await.unwrap();
        assert!(matches!(
            take_back(&pool, p.id).await,
            Err(StoreError::Duplicate(_))
        ));
        delete_parcel(&pool, again.id).await.unwrap();
        assert!(
            take_back(&pool, p.id)
                .await
                .unwrap()
                .handed_out_at
                .is_none()
        );
    }
}
