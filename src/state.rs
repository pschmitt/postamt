use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use jiff::tz::TimeZone;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::config::Config;
use crate::store;
use crate::webhook::{Change, Webhook};

/// The last rendered PNG and the ETag it was rendered for.
pub type PngCache = Arc<Mutex<Option<(String, Arc<Vec<u8>>)>>>;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub config: Arc<Config>,
    pub tz: TimeZone,
    pub display_token: Option<Arc<str>>,
    events: broadcast::Sender<u64>,
    revision: Arc<AtomicU64>,
    pub png_cache: PngCache,
    pub webhook: Option<Webhook>,
}

impl AppState {
    pub fn new(pool: SqlitePool, config: Config) -> anyhow::Result<Self> {
        let tz = TimeZone::get(&config.timezone)?;
        let display_token = config.display_token()?.map(Arc::from);
        let webhook = config.webhook.resolve()?.map(Webhook::start).transpose()?;
        let (events, _) = broadcast::channel(64);
        // Start from the clock, so clients notice a restart as a change.
        let revision = u64::try_from(store::now()).unwrap_or_default();
        Ok(Self {
            pool,
            config: Arc::new(config),
            tz,
            display_token,
            events,
            revision: Arc::new(AtomicU64::new(revision)),
            png_cache: Arc::default(),
            webhook,
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<u64> {
        self.events.subscribe()
    }

    /// Record that the stock changed and tell connected clients.
    pub async fn changed(&self) {
        if let Err(err) = store::touch(&self.pool).await {
            tracing::warn!(%err, "recording the change time failed");
        }
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.events.send(revision);
    }

    /// Like [`Self::changed`], and call the webhook. For changes that can
    /// show on the door display.
    pub async fn changed_with(&self, change: Change, id: i64) {
        self.changed().await;
        if let Some(webhook) = &self.webhook {
            webhook.send(change, id);
        }
    }
}
