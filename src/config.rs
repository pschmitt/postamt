use std::collections::BTreeMap;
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
    /// More e-paper panels, by name: each shows the same page at its own
    /// size, at `/display/<name>.png`. `[display]` is the default panel.
    #[serde(default)]
    pub displays: BTreeMap<String, PanelConfig>,
    #[serde(default)]
    pub tracking: TrackingConfig,
    /// Reading the recipient from a photo of the label.
    #[serde(default)]
    pub ocr: crate::recognise::OcrConfig,
    /// Called when the stock changes. Off without a URL.
    #[serde(default)]
    pub webhook: crate::webhook::WebhookConfig,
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

/// One more panel: its size and orientation; the content comes from
/// `[display]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelConfig {
    pub width: u32,
    pub height: u32,
    /// Clockwise rotation of the content: 0, 90, 180 or 270.
    #[serde(default)]
    pub rotate: u16,
    /// PNG bits per pixel when the request does not say: 1, 4 or 8.
    pub depth: Option<u8>,
    /// "de" or "en"; `[display]`'s by default.
    pub language: Option<String>,
    /// The webhook's receiver updates this panel on a `display.refresh`
    /// event: the app offers a button for it.
    #[serde(default)]
    pub refresh: bool,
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
        check_panel(
            "display",
            d.width,
            d.height,
            d.rotate,
            Some(&d.language),
            None,
        )?;
        for (name, p) in &self.displays {
            if name.is_empty()
                || name.len() > 32
                || !name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                bail!("display name {name:?}: use up to 32 of a-z, 0-9 and -");
            }
            check_panel(
                &format!("displays.{name}"),
                p.width,
                p.height,
                p.rotate,
                p.language.as_deref(),
                p.depth,
            )?;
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

    /// The page settings for a panel: `[display]` itself without a name,
    /// else `[display]` at the named panel's size. None for an unknown name.
    pub fn panel(&self, name: Option<&str>) -> Option<(DisplayConfig, Option<u8>)> {
        let Some(name) = name else {
            return Some((self.display.clone(), None));
        };
        let p = self.displays.get(name)?;
        let mut d = self.display.clone();
        d.width = p.width;
        d.height = p.height;
        d.rotate = p.rotate;
        if let Some(language) = &p.language {
            d.language.clone_from(language);
        }
        Some((d, p.depth))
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

fn check_panel(
    what: &str,
    width: u32,
    height: u32,
    rotate: u16,
    language: Option<&str>,
    depth: Option<u8>,
) -> anyhow::Result<()> {
    if !matches!(rotate, 0 | 90 | 180 | 270) {
        bail!("{what}.rotate must be 0, 90, 180 or 270");
    }
    if !(100..=4000).contains(&width) || !(100..=4000).contains(&height) {
        bail!("{what}.width and {what}.height must be between 100 and 4000");
    }
    if language.is_some_and(|l| !matches!(l, "de" | "en")) {
        bail!("{what}.language must be \"de\" or \"en\"");
    }
    if depth.is_some_and(|d| !matches!(d, 1 | 4 | 8)) {
        bail!("{what}.depth must be 1, 4 or 8");
    }
    Ok(())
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
    fn named_panels() {
        let config: Config = toml::from_str(
            "[display]\ntitle = \"Postamt\"\n[displays.flur]\nwidth = 800\nheight = 480\ndepth = 1\n",
        )
        .unwrap();
        config.validate().unwrap();
        let (d, depth) = config.panel(Some("flur")).unwrap();
        assert_eq!((d.width, d.height, depth), (800, 480, Some(1)));
        assert_eq!(d.title, "Postamt");
        assert!(config.panel(Some("nope")).is_none());
        let bad: Config = toml::from_str("[displays.Flur]\nwidth = 800\nheight = 480\n").unwrap();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn defaults_are_valid() {
        Config::load(None).unwrap();
    }
}
