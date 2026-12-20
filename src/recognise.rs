//! Who a parcel is for, read from a photo of its label: Tesseract reads the
//! text, and the words are matched against the known neighbours only. A
//! rough reading is enough for that, and nothing is matched that is not on
//! the list. The photo is never stored.

use std::{process::Stdio, sync::LazyLock, time::Duration};

use anyhow::{Context, bail};
use serde::Deserialize;
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore};

use crate::store::Neighbour;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OcrConfig {
    /// Read the recipient from a photo of the label when a parcel is scanned.
    pub enable: bool,
    /// The Tesseract binary.
    pub command: String,
    /// Tesseract languages, joined with "+".
    pub languages: String,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enable: true,
            command: "tesseract".into(),
            languages: "deu+eng".into(),
        }
    }
}

/// One Tesseract at a time: it uses every core on its own.
static RUNNING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

/// The text on an image (JPEG or PNG), read by Tesseract.
pub async fn read_text(config: &OcrConfig, image: &[u8]) -> anyhow::Result<String> {
    let _permit = RUNNING.acquire().await?;
    let mut child = Command::new(&config.command)
        // Sparse text: a label is scattered blocks, not a page.
        .args(["stdin", "stdout", "-l", &config.languages, "--psm", "11"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("starting {}", config.command))?;
    let mut stdin = child.stdin.take().context("tesseract stdin")?;
    stdin.write_all(image).await?;
    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .context("tesseract took too long")??;
    if !output.status.success() {
        bail!("tesseract failed: {}", output.status);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Words that say nothing about who it is.
const STOP_WORDS: &[&str] = &[
    "familie", "family", "fam", "herr", "herrn", "frau", "und", "and", "the", "von", "van", "der",
    "den", "die", "das", "og", "eg", "links", "rechts", "mitte",
];

/// Lower case, umlauts and accents folded, split into words of three or
/// more letters or digits.
fn words(text: &str) -> Vec<String> {
    let mut folded = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' | 'à' | 'á' | 'â' | 'å' => folded.push('a'),
            'ö' | 'ò' | 'ó' | 'ô' | 'ø' => folded.push('o'),
            'ü' | 'ù' | 'ú' | 'û' => folded.push('u'),
            'é' | 'è' | 'ê' | 'ë' => folded.push('e'),
            'ç' => folded.push('c'),
            'ñ' => folded.push('n'),
            'ı' | 'í' | 'ì' | 'î' | 'ï' => folded.push('i'),
            'ş' => folded.push('s'),
            'ğ' => folded.push('g'),
            'ß' => folded.push_str("ss"),
            c if c.is_ascii_alphanumeric() => folded.push(c),
            _ => folded.push(' '),
        }
    }
    folded
        .split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// How well one name word appears among the label's words: 1 for exact,
/// less for a near miss (OCR reads "rn" for "m", drops an umlaut dot).
fn word_match(word: &str, label: &[String]) -> f32 {
    let len = word.chars().count();
    label
        .iter()
        .map(|l| {
            if l == word {
                1.0
            } else if len >= 5 && edit_distance(word, l) <= 1 {
                0.8
            } else if len >= 8 && edit_distance(word, l) <= 2 {
                0.6
            } else {
                0.0
            }
        })
        .fold(0.0, f32::max)
}

/// 0–1: how well a name (or door label) is found on the label. The last
/// word, usually the surname, counts double.
fn name_score(name: &str, label: &[String]) -> f32 {
    let words: Vec<String> = words(name)
        .into_iter()
        .filter(|w| !STOP_WORDS.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    let Some(last) = words.len().checked_sub(1) else {
        return 0.0;
    };
    let (mut found, mut total) = (0.0, 0.0);
    for (i, w) in words.iter().enumerate() {
        let weight = w.chars().count() as f32 * if i == last { 2.0 } else { 1.0 };
        found += word_match(w, label) * weight;
        total += weight;
    }
    found / total
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub neighbour_id: i64,
    pub score: f32,
}

/// The neighbour the label text names, if one stands out.
pub fn best_match(text: &str, neighbours: &[Neighbour]) -> Option<Match> {
    let label = words(text);
    let mut scored: Vec<Match> = neighbours
        .iter()
        .map(|n| {
            let score = [Some(n.name.as_str()), n.door_label.as_deref()]
                .into_iter()
                .flatten()
                .map(|name| name_score(name, &label))
                .fold(0.0, f32::max);
            Match {
                neighbour_id: n.id,
                score,
            }
        })
        .collect();
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    let best = scored.first()?.clone();
    let runner_up = scored.get(1).map_or(0.0, |m| m.score);
    (best.score >= 0.55 && best.score - runner_up >= 0.15).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neighbour(id: i64, name: &str, door: Option<&str>) -> Neighbour {
        Neighbour {
            id,
            name: name.into(),
            door_label: door.map(Into::into),
            unit: None,
            note: None,
            created_at: 0,
            in_stock: 0,
            last_parcel_at: None,
        }
    }

    fn house() -> Vec<Neighbour> {
        vec![
            neighbour(1, "Familie Müller", Some("Müller")),
            neighbour(2, "Aylin Kaya", None),
            neighbour(3, "Jonas Wagner", Some("Wagner / Brandt")),
            neighbour(4, "Hausverwaltung Becker", None),
        ]
    }

    const LABEL: &str = "DHL PAKET\nVon: Versandhaus GmbH, Postfach 12, 90000 Nürnberg\n\
        An:\nA. Kaya\nMusterstraße 5\n10589 Berlin\n";

    #[test]
    fn finds_the_surname() {
        let m = best_match(LABEL, &house()).unwrap();
        assert_eq!(m.neighbour_id, 2);
    }

    #[test]
    fn tolerates_ocr_mistakes_and_folded_umlauts() {
        let m = best_match("Empfänger: Herrn K. Mueler\n10589 Berlin", &house()).unwrap();
        assert_eq!(m.neighbour_id, 1);
        let m = best_match("BRANDT Lena\nMusterstr. 5", &house()).unwrap();
        assert_eq!(m.neighbour_id, 3);
    }

    #[test]
    fn no_guess_without_a_name() {
        assert_eq!(best_match("DHL PAKET 10589 Berlin Familie", &house()), None);
        assert_eq!(best_match("", &house()), None);
    }

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("mueller", "muller"), 1);
        assert_eq!(edit_distance("kaya", "kaya"), 0);
        assert_eq!(edit_distance("abc", ""), 3);
    }
}
