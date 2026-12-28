//! Optional webhook: tells another service, such as Home Assistant, that the
//! stock changed, so it can fetch the door display right away.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use openidconnect::url::Url;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// Waits before the second and third attempt.
const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(5)];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WebhookConfig {
    /// Where to POST. For an address that is a secret, use `url_file`.
    pub url: Option<String>,
    /// File holding the URL.
    pub url_file: Option<PathBuf>,
}

impl WebhookConfig {
    /// The URL to call; None when no webhook is configured.
    pub fn resolve(&self) -> anyhow::Result<Option<Url>> {
        let (text, key) = match (&self.url, &self.url_file) {
            (None, None) => return Ok(None),
            (Some(_), Some(_)) => bail!("webhook: set url or url_file, not both"),
            (Some(url), None) => (url.clone(), "webhook.url"),
            (None, Some(path)) => (
                std::fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?,
                "webhook.url_file",
            ),
        };
        // The value stays out of the message: it may hold a secret.
        match Url::parse(text.trim()) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(Some(url)),
            _ => bail!("{key} must be an http:// or https:// URL"),
        }
    }
}

/// What happened.
#[derive(Debug, Clone, Copy, Serialize)]
pub enum Change {
    #[serde(rename = "parcel.received")]
    ParcelReceived,
    #[serde(rename = "parcel.updated")]
    ParcelUpdated,
    #[serde(rename = "parcel.handed_out")]
    ParcelHandedOut,
    #[serde(rename = "parcel.taken_back")]
    ParcelTakenBack,
    #[serde(rename = "parcel.deleted")]
    ParcelDeleted,
    #[serde(rename = "neighbour.updated")]
    NeighbourUpdated,
    #[serde(rename = "neighbour.archived")]
    NeighbourArchived,
    /// Someone asked for a panel to be updated now.
    #[serde(rename = "display.refresh")]
    DisplayRefresh,
}

/// The request body. No names or tracking numbers: the receiver may log it.
#[derive(Debug, Serialize)]
struct Payload {
    event: Change,
    /// The parcel's or neighbour's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    /// The panel to update.
    #[serde(skip_serializing_if = "Option::is_none")]
    panel: Option<String>,
}

/// Queues changes for the task that delivers them, in order, so requests to
/// the app never wait for the receiver.
#[derive(Debug, Clone)]
pub struct Webhook {
    queue: mpsc::UnboundedSender<Payload>,
    http: reqwest::Client,
    url: Url,
}

impl Webhook {
    /// Start the delivery task. Needs a Tokio runtime.
    pub fn start(url: Url) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let (queue, mut rx) = mpsc::unbounded_channel::<Payload>();
        let hook = Self { queue, http, url };
        let (http, url) = (hook.http.clone(), hook.url.clone());
        tokio::spawn(async move {
            while let Some(payload) = rx.recv().await {
                deliver(&http, &url, &payload).await;
            }
        });
        Ok(hook)
    }

    pub fn send(&self, event: Change, id: i64) {
        let _ = self.queue.send(Payload {
            event,
            id: Some(id),
            panel: None,
        });
    }

    /// Ask the receiver to update a panel now. One attempt, awaited: whoever
    /// asked wants to know whether it was taken.
    pub async fn refresh(&self, panel: &str) -> anyhow::Result<()> {
        let payload = Payload {
            event: Change::DisplayRefresh,
            id: None,
            panel: Some(panel.to_owned()),
        };
        post(&self.http, &self.url, &payload).await
    }
}

async fn deliver(http: &reqwest::Client, url: &Url, payload: &Payload) {
    let mut waits = RETRY_AFTER.into_iter();
    loop {
        let err = match post(http, url, payload).await {
            Ok(()) => {
                tracing::info!(event = ?payload.event, id = ?payload.id, "webhook sent");
                return;
            }
            Err(err) => err,
        };
        let Some(wait) = waits.next() else {
            tracing::warn!(%err, event = ?payload.event, id = ?payload.id, "webhook failed, giving up");
            return;
        };
        tokio::time::sleep(wait).await;
    }
}

async fn post(http: &reqwest::Client, url: &Url, payload: &Payload) -> anyhow::Result<()> {
    let response = http
        .post(url.as_str())
        .header("content-type", "application/json")
        .body(serde_json::to_vec(payload)?)
        .send()
        .await
        // The URL may hold a secret: keep it out of the log.
        .map_err(reqwest::Error::without_url)?;
    if !response.status().is_success() {
        bail!("the receiver answered {}", response.status());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_or_file() {
        let none = WebhookConfig::default();
        assert!(none.resolve().unwrap().is_none());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("url");
        std::fs::write(&path, "https://ha.example.org/api/webhook/x\n").unwrap();
        let mut config = WebhookConfig {
            url: None,
            url_file: Some(path),
        };
        assert_eq!(config.resolve().unwrap().unwrap().path(), "/api/webhook/x");

        config.url = Some("https://ha.example.org/".into());
        assert!(config.resolve().is_err());

        let bad = WebhookConfig {
            url: Some("ftp://s3cret".into()),
            url_file: None,
        };
        assert!(!bad.resolve().unwrap_err().to_string().contains("s3cret"));
    }
}
