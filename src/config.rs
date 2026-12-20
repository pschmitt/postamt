use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Address the HTTP server binds to.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// SQLite database file.
    #[serde(default = "default_database")]
    pub database: PathBuf,
    /// IANA time zone for dates on the display.
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub display: DisplayConfig,
    #[serde(default)]
    pub tracking: TrackingConfig,
    /// Reading the recipient from a photo of the label.
    #[serde(default)]
    pub ocr: crate::recognise::OcrConfig,
    /// OpenID Connect sign-in. Without it, the app is open to anyone who
    /// reaches it.
    pub auth: Option<crate::auth::AuthConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DisplayConfig {
    /// Image size in pixels, as the panel expects it.
    pub width: u32,
    pub height: u32,
    /// Clockwise rotation of the content: 0, 90, 180 or 270.
    pub rotate: u16,
    /// "de" or "en".
    pub language: String,
    pub title: String,
    /// Line under the title, e.g. whose door this is.
    pub subtitle: Option<String>,
    /// Line at the bottom, e.g. when to ring.
    pub footer: Option<String>,
    /// File holding a token that `/display*` requests must pass as `?token=`.
    pub token_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TrackingConfig {
    /// The recipients' postcode, passed to carriers whose tracking page
    /// shows more with it (DHL).
    pub postcode: Option<String>,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        // Kindle Paperwhite 4 in portrait.
        Self {
            width: 1072,
            height: 1448,
            rotate: 0,
            language: "de".into(),
            title: "Postamt".into(),
            subtitle: None,
            footer: None,
            token_file: None,
        }
    }
}

fn default_listen() -> String {
    "127.0.0.1:7790".into()
}

fn default_database() -> PathBuf {
    "postamt.sqlite3".into()
}

fn default_timezone() -> String {
    "Europe/Berlin".into()
}

impl Config {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        let config: Self = match path {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?;
                toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
            }
            None => toml::from_str("")?,
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> anyhow::Result<()> {
        let d = &self.display;
        if !matches!(d.rotate, 0 | 90 | 180 | 270) {
            bail!("display.rotate must be 0, 90, 180 or 270");
        }
        if !(100..=4000).contains(&d.width) || !(100..=4000).contains(&d.height) {
            bail!("display.width and display.height must be between 100 and 4000");
        }
        if !matches!(d.language.as_str(), "de" | "en") {
            bail!("display.language must be \"de\" or \"en\"");
        }
        if let Some(postcode) = &self.tracking.postcode
            && (postcode.is_empty()
                || postcode.len() > 10
                || !postcode.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            bail!("tracking.postcode must be up to 10 letters or digits");
        }
        if let Some(auth) = &self.auth {
            auth.validate()?;
        }
        jiff::tz::TimeZone::get(&self.timezone)
            .with_context(|| format!("unknown timezone {}", self.timezone))?;
        Ok(())
    }

    /// The display token, read from `display.token_file`.
    pub fn display_token(&self) -> anyhow::Result<Option<String>> {
        let Some(path) = &self.display.token_file else {
            return Ok(None);
        };
        let token = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?
            .trim()
            .to_owned();
        if token.is_empty() {
            bail!("{} is empty", path.display());
        }
        Ok(Some(token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let text = include_str!("../examples/config.toml");
        let config: Config = toml::from_str(text).unwrap();
        config.validate().unwrap();
    }

    #[test]
    fn defaults_are_valid() {
        Config::load(None).unwrap();
    }
}
