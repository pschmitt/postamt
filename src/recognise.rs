//! Who a parcel is for, read from a photo of its label: Tesseract reads the
//! text, the recipient's name is taken from the address block (the line
//! above the street above the postcode), and a name read before is
//! recognised again despite small OCR errors. The photo is never stored.

use std::{process::Stdio, sync::LazyLock, time::Duration};

use anyhow::{Context, bail};
use regex::Regex;
use serde::Deserialize;
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore};

use crate::store::Neighbour;

/// What reads the text on a label photo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// Tesseract, run for each photo.
    #[default]
    Tesseract,
    /// RapidOCR (PaddleOCR models) as a service (`ocr/rapidocr-server.py`):
    /// much better on photographed labels. Tesseract reads when it fails.
    Rapidocr,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OcrConfig {
    /// Read the recipient from a photo of the label when a parcel is scanned.
    pub enable: bool,
    pub engine: Engine,
    /// The RapidOCR service, for `engine = "rapidocr"`.
    pub rapidocr_url: String,
    /// The Tesseract binary.
    pub command: String,
    /// Tesseract languages, joined with "+".
    pub languages: String,
    /// The street all parcels go to ("Goslarer Ufer 5a"): the name is
    /// printed right above it.
    pub street: Option<String>,
    /// Keep the last this many label photos and their text next to the
    /// database (in ocr-photos/), to see why a label was not read. 0: none.
    pub keep_photos: usize,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enable: true,
            engine: Engine::Tesseract,
            rapidocr_url: "http://127.0.0.1:7791".into(),
            command: "tesseract".into(),
            languages: "deu+eng".into(),
            street: None,
            keep_photos: 0,
        }
    }
}

/// One Tesseract at a time: it uses every core on its own.
static RUNNING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

/// The text on an image (JPEG or PNG), one line of the label per line.
pub async fn read_text(config: &OcrConfig, image: &[u8]) -> anyhow::Result<String> {
    if config.engine == Engine::Rapidocr {
        match rapidocr(config, image).await {
            Ok(text) => return Ok(text),
            Err(err) => tracing::warn!(%err, "RapidOCR failed, reading with Tesseract"),
        }
    }
    tesseract(config, image).await
}

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .expect("HTTP client")
});

/// One text box RapidOCR found.
#[derive(Debug, Clone, Deserialize)]
struct TextBox {
    text: String,
    /// x0, y0, x1, y1.
    #[serde(rename = "box")]
    bounds: [f32; 4],
}

#[derive(Deserialize)]
struct RapidReply {
    lines: Vec<TextBox>,
}

async fn rapidocr(config: &OcrConfig, image: &[u8]) -> anyhow::Result<String> {
    let url = format!("{}/read", config.rapidocr_url.trim_end_matches('/'));
    let reply = HTTP
        .post(url)
        .header("content-type", "application/octet-stream")
        .body(image.to_vec())
        .send()
        .await?
        .error_for_status()?;
    let reply: RapidReply = serde_json::from_slice(&reply.bytes().await?)?;
    Ok(layout(reply.lines))
}

/// RapidOCR's text boxes as the label's lines. Boxes side by side on one
/// line ("An:" and the name) are joined; boxes far apart on it start
/// another column. Columns (lines whose extents overlap) are written one
/// after the other, left first, each top to bottom, so the address block
/// stays together whatever is printed beside it.
fn layout(mut boxes: Vec<TextBox>) -> String {
    let middle = |b: &TextBox| (b.bounds[1] + b.bounds[3]) / 2.0;
    let height = |b: &TextBox| (b.bounds[3] - b.bounds[1]).max(1.0);
    boxes.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
    let mut rows: Vec<Vec<TextBox>> = Vec::new();
    for b in boxes {
        if let Some(row) = rows.last_mut()
            && (middle(&b) - middle(&row[0])).abs() < 0.5 * height(&row[0]).min(height(&b))
        {
            row.push(b);
        } else {
            rows.push(vec![b]);
        }
    }
    // Pieces of lines: (x0, x1, text), top to bottom.
    let mut pieces: Vec<(f32, f32, String)> = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.bounds[0].total_cmp(&b.bounds[0]));
        let mut piece: Option<(f32, f32, String)> = None;
        for (i, b) in row.iter().enumerate() {
            let far = i > 0 && {
                let before = &row[i - 1];
                b.bounds[0] - before.bounds[2] > 3.0 * height(before).max(height(b))
            };
            match piece.as_mut() {
                Some((_, x1, text)) if !far => {
                    text.push(' ');
                    text.push_str(b.text.trim());
                    *x1 = b.bounds[2];
                }
                _ => {
                    pieces.extend(piece.take());
                    piece = Some((b.bounds[0], b.bounds[2], b.text.trim().to_owned()));
                }
            }
        }
        pieces.extend(piece);
    }
    // Columns: (x0, x1, lines).
    let mut columns: Vec<(f32, f32, Vec<String>)> = Vec::new();
    for (x0, x1, text) in pieces {
        match columns.iter_mut().find(|(c0, c1, _)| x0 < *c1 && *c0 < x1) {
            Some((c0, c1, lines)) => {
                *c0 = c0.min(x0);
                *c1 = c1.max(x1);
                lines.push(text);
            }
            None => columns.push((x0, x1, vec![text])),
        }
    }
    columns.sort_by(|a, b| a.0.total_cmp(&b.0));
    columns
        .into_iter()
        .flat_map(|(_, _, lines)| lines)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text on an image, read by Tesseract.
async fn tesseract(config: &OcrConfig, image: &[u8]) -> anyhow::Result<String> {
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

/// "10589 Berlin", "D-10589 Berlin": a German postcode and a town.
static POSTCODE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^0-9])(?:D[- ]?)?([0-9]{5})\s+\p{Lu}\p{L}{2,}").expect("postcode regex")
});

/// A street and house number ("Goslarer Ufer 5a", "Am Hof 12-14"), or a
/// Packstation, Postfiliale or Postfach.
static STREET_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\p{L}{2,}.*\s[0-9]{1,4}\s?[a-z]?(?:\s*[-/]\s*[0-9]{1,4}\s?[a-z]?)?$|^(?:packstation|postfiliale|postfach|paketshop)\b)",
    )
    .expect("street regex")
});

/// "c/o Schmitt", "bei Schmitt", "z. Hd.": the delivery address, not the
/// recipient.
static CARE_OF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:c\s*/\s*o|bei|z\.?\s*hd\.?|zu\s+h(?:a|ä)nden)\b").expect("c/o regex")
});

/// "An:", "Empfänger:", "Herrn", "Frau": words before the name.
static NAME_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:an|to|empf(?:a|ä)nger(?:in)?|recipient|ship\s+to|deliver\s+to)\s*:?\s+|(?:herrn?|frau|mr\.?|mrs\.?|ms\.?)\s+)+")
        .expect("prefix regex")
});

/// Words printed on labels that are never part of a name: carriers,
/// products, label headings.
const LABEL_WORDS: &[&str] = &[
    "absender",
    "amazon",
    "dhl",
    "dpd",
    "express",
    "gls",
    "gogreen",
    "hermes",
    "kleinpaket",
    "paket",
    "packet",
    "parcel",
    "post",
    "prime",
    "retoure",
    "sendung",
    "sendungsnummer",
    "shipment",
    "tracking",
    "ups",
    "warenpost",
    "germany",
    "deutschland",
];

/// A line as a name, or None if it does not look like one.
fn clean_name(line: &str) -> Option<String> {
    if line
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| LABEL_WORDS.contains(&w.to_lowercase().as_str()))
    {
        return None;
    }
    let line = NAME_PREFIX.replace(line.trim(), "");
    let line = line.trim_matches(|c: char| !c.is_alphanumeric());
    let name = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    let digits = name.chars().filter(char::is_ascii_digit).count();
    let other = name
        .chars()
        .filter(|c| !c.is_alphanumeric() && *c != ' ')
        .count();
    let looks_like_a_name = letters >= 3
        && name.chars().count() <= 60
        && digits == 0
        && other * 5 <= letters
        && name.chars().next().is_some_and(char::is_uppercase);
    looks_like_a_name.then_some(name)
}

/// What is known about the address all parcels go to.
#[derive(Debug, Clone, Copy, Default)]
pub struct Address<'a> {
    /// "10589".
    pub postcode: Option<&'a str>,
    /// The street, with or without the house number: "Goslarer Ufer 5a".
    pub street: Option<&'a str>,
}

/// The first line that reads as a name, walking up from `at` (exclusive):
/// c/o lines and OCR noise are skipped, a street line ends the search once a
/// street was passed.
fn name_above(
    lines: &[&str],
    at: usize,
    mut street_seen: bool,
    our_street: Option<&str>,
) -> Option<String> {
    for line in lines[..at].iter().rev().take(5) {
        // Our street again, split from its house number by the OCR: never
        // a name.
        if our_street.is_some_and(|s| is_our_street(line, s)) {
            street_seen = true;
            continue;
        }
        if STREET_LINE.is_match(line) {
            if street_seen {
                return None;
            }
            street_seen = true;
            continue;
        }
        if CARE_OF.is_match(line) {
            continue;
        }
        // Specks and stray marks ("~ |", a lone house number) are skipped;
        // the first line with real letters is the name or there is none: a
        // garbled name line must not let the search climb to "GERMANY" or
        // the carrier's heading.
        if line.chars().filter(|c| c.is_alphabetic()).count() < 3 {
            continue;
        }
        return clean_name(line);
    }
    None
}

/// Whether a line holds our street: every word of it found, allowing for
/// small OCR errors.
fn is_our_street(line: &str, street: &str) -> bool {
    let wanted: Vec<String> = words(street)
        .into_iter()
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    let found = words(line);
    // Short street words ("Ufer", "Weg") may be misread by a letter too.
    let near = |w: &str| {
        found.iter().any(|f| {
            let d = edit_distance(w, f);
            d == 0 || (w.chars().count() >= 4 && d <= 1) || (w.chars().count() >= 8 && d <= 2)
        })
    };
    !wanted.is_empty() && wanted.iter().all(|w| near(w))
}

/// Same postcode, or one digit misread.
fn near_postcode(code: &str, own: &str) -> bool {
    code.len() == own.len()
        && code
            .bytes()
            .zip(own.bytes())
            .filter(|(a, b)| a != b)
            .count()
            <= 1
}

/// The recipient's name from the label's address block. Every parcel here
/// goes to the same street, so the line above it is the best guess; else
/// the block with our postcode (the sender's address is on the label too),
/// else the last block (the recipient is printed below the sender).
pub fn recipient_name(text: &str, address: Address) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(street) = address.street {
        let found = lines
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, l)| is_our_street(l, street))
            .find_map(|(i, _)| name_above(&lines, i, true, Some(street)));
        if found.is_some() {
            return found;
        }
    }
    let blocks: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let code = POSTCODE_LINE.captures(l)?.get(1)?.as_str();
            Some((i, code))
        })
        .collect();
    let (at, _) = address
        .postcode
        .and_then(|own| {
            blocks
                .iter()
                .rev()
                .find(|(_, code)| near_postcode(code, own))
        })
        .or_else(|| blocks.last())
        .copied()?;
    name_above(&lines, at, false, address.street)
}

/// The name on a photo taken of the name itself (no address block needed):
/// the address block's name if there is one, else the first line that reads
/// as a name of two words or more, else the first of one word. Our street,
/// street lines and c/o lines are never names.
pub fn any_name(text: &str, address: Address) -> Option<String> {
    if let Some(name) = recipient_name(text, address) {
        return Some(name);
    }
    let candidates: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| !STREET_LINE.is_match(l) && !CARE_OF.is_match(l))
        .filter(|l| !address.street.is_some_and(|s| is_our_street(l, s)))
        .filter_map(clean_name)
        .collect();
    candidates
        .iter()
        .find(|n| n.split_whitespace().count() >= 2)
        .or(candidates.first())
        .cloned()
}

/// The known neighbour a name read off a label stands for: every word of the
/// one is found in the other, allowing for small OCR errors.
pub fn same_person<'a>(name: &str, known: &'a [Neighbour]) -> Option<&'a Neighbour> {
    let read = words(name);
    known
        .iter()
        .map(|n| {
            let score = [Some(n.name.as_str()), n.door_label.as_deref()]
                .into_iter()
                .flatten()
                .map(|k| name_score(k, &read).min(name_score(name, &words(k))))
                .fold(0.0, f32::max);
            (n, score)
        })
        .filter(|(_, score)| *score >= 0.8)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| n)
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

    #[test]
    fn reads_the_recipient_from_the_address_block() {
        // Tesseract's reading of an Amazon Logistics label.
        let text = "MUC3\nPhilipp Schmitt und Bergmann\nGoslarer Ufer 5a\n10589 Berlin , Germany\nst\nDE6160204373\n[ SAME_DAY |";
        assert_eq!(
            recipient_name(
                text,
                Address {
                    postcode: Some("10589"),
                    street: None
                }
            )
            .as_deref(),
            Some("Philipp Schmitt und Bergmann")
        );
        assert_eq!(
            recipient_name(text, Address::default()).as_deref(),
            Some("Philipp Schmitt und Bergmann")
        );
    }

    #[test]
    fn skips_the_sender_and_care_of() {
        let text = "Absender: Versandhaus GmbH\nIndustriestr. 4\n33330 Gütersloh\nDHL PAKET\nHerrn\nMax Mustermann\nc/o Schmitt\nGoslarer Ufer 5a\nD-10589 Berlin";
        assert_eq!(
            recipient_name(
                text,
                Address {
                    postcode: Some("10589"),
                    street: None
                }
            )
            .as_deref(),
            Some("Max Mustermann")
        );
        // Our postcode is not on it: the last block.
        let other = text.replace("10589", "12345");
        assert_eq!(
            recipient_name(
                &other,
                Address {
                    postcode: Some("10589"),
                    street: None
                }
            )
            .as_deref(),
            Some("Max Mustermann")
        );
        assert_eq!(
            recipient_name(
                "An: Frau Aylin Kaya\nPackstation 117\n10589 Berlin",
                Address::default()
            )
            .as_deref(),
            Some("Aylin Kaya")
        );
        assert_eq!(recipient_name("no address here", Address::default()), None);
        assert_eq!(
            recipient_name("DE6160204373\n10589 Berlin", Address::default()),
            None
        );
    }

    #[test]
    fn finds_the_name_by_our_street() {
        let ours = Address {
            postcode: Some("10589"),
            street: Some("Goslarer Ufer 5a"),
        };
        // Postcode line garbled, noise between name and street.
        let text = "DHL\nAylin Kaya\n~ |\nGoslarer Ufcr 5a\n1O58g Berl1n";
        assert_eq!(recipient_name(text, ours).as_deref(), Some("Aylin Kaya"));
        // The street split from its number, and printed twice: never the name.
        let text =
            "DHL KLEINPAKET\nAnika Bergmann\nGoslarer Ufer\n3\n5a\nGoslarer Ufer\n10589 Berlin";
        assert_eq!(
            recipient_name(text, ours).as_deref(),
            Some("Anika Bergmann")
        );
        let text = "DHL KLEINPAKET\n/\\H!\nGoslarer Ufer\n3\n5a\nGoslarer Ufer";
        assert_eq!(recipient_name(text, ours), None);
        // A garbled name line: no name, not whatever is printed above it.
        let text = "SRMANY\nAr\nitt\n/\\H!(:] H\"'(]YI.)M\nGoslarer Ufer\n3\n5a\nGoslarer Ufer\n1\n10589 Rerlin\nGERMANY";
        assert_eq!(recipient_name(text, ours), None);
        // A Dialogpost letter: the flat number on its own line.
        let text = "DV 08.26 0.36\nPhilipp Schmitt\n5a\nGoslarer Ufer 5 a\n10589 Berlin";
        assert_eq!(
            recipient_name(text, ours).as_deref(),
            Some("Philipp Schmitt")
        );
        // One digit of the postcode misread, no street setting.
        let text = "Jonas Wagner\nGoslarer Ufer 5a\n10539 Berlin";
        let pc = Address {
            postcode: Some("10589"),
            street: None,
        };
        assert_eq!(recipient_name(text, pc).as_deref(), Some("Jonas Wagner"));
    }

    #[test]
    fn lays_out_rapidocr_boxes() {
        let b = |text: &str, bounds: [f32; 4]| TextBox {
            text: text.into(),
            bounds,
        };
        let text = layout(vec![
            b("Goslarer Ufer 5a", [580.0, 255.0, 760.0, 280.0]),
            b("Anika Bergmann", [579.0, 210.0, 740.0, 235.0]),
            // Slightly lower, to the left: the same line.
            b("An:", [509.0, 216.0, 545.0, 240.0]),
            // Far to the right on the name's line: another column.
            b("Paket Express", [1300.0, 212.0, 1500.0, 234.0]),
            b("DHL KLEINPAKET", [680.0, 0.0, 900.0, 30.0]),
        ]);
        assert_eq!(
            text,
            "DHL KLEINPAKET\nAn: Anika Bergmann\nGoslarer Ufer 5a\nPaket Express"
        );
        let ours = Address {
            postcode: Some("10589"),
            street: Some("Goslarer Ufer 5a"),
        };
        assert_eq!(
            recipient_name(&text, ours).as_deref(),
            Some("Anika Bergmann")
        );
    }

    #[test]
    fn reads_a_name_without_an_address() {
        let ours = Address {
            postcode: Some("10589"),
            street: Some("Goslarer Ufer 5a"),
        };
        assert_eq!(
            any_name("~ |\nAnika Bergmann\n", ours).as_deref(),
            Some("Anika Bergmann")
        );
        assert_eq!(
            any_name("Goslarer Ufer\nBergmann", ours).as_deref(),
            Some("Bergmann")
        );
        assert_eq!(any_name("12345\n~~", ours), None);
    }

    #[test]
    fn recognises_a_known_name_again() {
        let known = house();
        assert_eq!(same_person("Aylin Kaya", &known).map(|n| n.id), Some(2));
        assert_eq!(same_person("AYLIN KAYA", &known).map(|n| n.id), Some(2));
        assert_eq!(same_person("Müller", &known).map(|n| n.id), Some(1));
        // Same surname, someone else.
        assert!(same_person("Max Wagner", &known).is_none());
        assert!(same_person("Unbekannt Person", &known).is_none());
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
