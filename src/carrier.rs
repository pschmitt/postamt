//! Carriers and tracking-number recognition.
//!
//! A shipping label carries several codes: routing codes, the tracking number,
//! sometimes a 2D code with everything at once. The scanner sends every code it
//! saw; [`classify`] scores each one and [`best`] picks the code that looks most
//! like a tracking number.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Carrier {
    Dhl,
    Dpd,
    Hermes,
    Amazon,
    Ups,
    Gls,
    Post,
    Other,
}

impl Carrier {
    pub const ALL: [Self; 8] = [
        Self::Dhl,
        Self::Hermes,
        Self::Dpd,
        Self::Amazon,
        Self::Gls,
        Self::Ups,
        Self::Post,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dhl => "dhl",
            Self::Dpd => "dpd",
            Self::Hermes => "hermes",
            Self::Amazon => "amazon",
            Self::Ups => "ups",
            Self::Gls => "gls",
            Self::Post => "post",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }

    /// The carrier's name as printed on its labels.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dhl => "DHL",
            Self::Dpd => "DPD",
            Self::Hermes => "Hermes",
            Self::Amazon => "Amazon",
            Self::Ups => "UPS",
            Self::Gls => "GLS",
            Self::Post => "Deutsche Post",
            Self::Other => "",
        }
    }

    /// The carrier's public tracking page for a tracking number.
    /// The carrier's tracking page. With the recipients' postcode, DHL's
    /// shows the full status.
    pub fn tracking_url(self, tracking: &str, postcode: Option<&str>) -> Option<String> {
        let t = tracking;
        // Letter franking IDs (Dialogpost and the like) cannot be tracked.
        if self == Self::Post && is_franking_id(t) {
            return None;
        }
        Some(match self {
            Self::Dhl | Self::Post => {
                let zip = postcode.map(|z| format!("&zip={z}")).unwrap_or_default();
                format!(
                    "https://www.dhl.de/de/privatkunden/pakete-empfangen/verfolgen.html?piececode={t}{zip}"
                )
            }
            Self::Dpd => format!("https://tracking.dpd.de/status/de_DE/parcel/{t}"),
            Self::Hermes => {
                format!(
                    "https://www.myhermes.de/empfangen/sendungsverfolgung/sendungsinformation#{t}"
                )
            }
            Self::Amazon => format!("https://track.amazon.de/tracking/{t}"),
            Self::Ups => format!("https://www.ups.com/track?tracknum={t}"),
            Self::Gls => format!("https://gls-group.com/DE/de/paketverfolgung?match={t}"),
            Self::Other => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    /// The tracking number, normalised.
    pub tracking: String,
    pub carrier: Carrier,
    /// Other carriers that use the same number format.
    pub alternatives: Vec<Carrier>,
    /// 0–100: how sure we are that this is a tracking number.
    pub score: u8,
    /// The code as the scanner read it.
    pub raw: String,
}

/// Upper-case, drop whitespace, separators and GS1 control characters.
/// The recipients' postcode for tracking links, set once at start.
static POSTCODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_postcode(postcode: &str) {
    let _ = POSTCODE.set(postcode.to_owned());
}

/// The tracking page for a stored parcel, with the configured postcode.
pub fn tracking_link(carrier: &str, tracking: &str) -> Option<String> {
    Carrier::parse(carrier)?.tracking_url(tracking, POSTCODE.get().map(String::as_str))
}

/// A Deutsche Post letter's franking ID: 20 hex digits, printed under the
/// letter's DataMatrix ("06 2FE1 25A0 08 5000 0228"), or the hex of a binary
/// matrix code (see `normalize`).
fn is_franking_id(t: &str) -> bool {
    t.starts_with("DP")
        || (t.starts_with("403") && t.contains('+'))
        || (t.len() == 20 && t.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The letter DataMatrix of Deutsche Post (Dialogpost, Frankit, Internet-
/// marke) is binary after an ASCII "DEA" header. Scanners hand the bytes over
/// as Latin-1 text; keep them as hex instead of dropping what is not
/// printable.
fn binary_franking(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix("DEA")?;
    let binary = rest.chars().any(|c| c.is_control() || !c.is_ascii());
    if !binary || rest.chars().any(|c| u32::from(c) > 0xFF) {
        return None;
    }
    let hex: String = rest
        .chars()
        .map(|c| format!("{:02X}", u32::from(c)))
        .collect();
    Some(format!("DP{}", &hex[..hex.len().min(40)]))
}

pub fn normalize(raw: &str) -> String {
    // Scanners may prefix the AIM symbology identifier: "]" plus a code
    // letter and a modifier, such as "]C1" for GS1-128 or "]d2" for GS1
    // DataMatrix. It names the barcode type, not the data.
    let raw = raw.trim_start();
    let raw = match raw.as_bytes() {
        [b']', letter, modifier, ..]
            if letter.is_ascii_alphabetic() && modifier.is_ascii_alphanumeric() =>
        {
            &raw[3..]
        }
        _ => raw,
    };
    if let Some(franking) = binary_franking(raw) {
        return franking;
    }
    let mut s: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '-')
        .collect::<String>()
        .to_uppercase();
    // A GS1 application identifier written as "(00)".
    if let Some(rest) = s.strip_prefix("(00)") {
        s = format!("00{rest}");
    }
    s
}

struct Rule {
    pattern: Regex,
    carrier: Carrier,
    alternatives: &'static [Carrier],
    score: u8,
    /// Capture group holding the tracking number (0 = the whole code).
    group: usize,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rule = |pattern: &str, carrier, alternatives, score, group| Rule {
        pattern: Regex::new(pattern).expect("valid carrier pattern"),
        carrier,
        alternatives,
        score,
        group,
    };
    use Carrier::*;
    vec![
        // DPD label barcode: % + postcode (7) + parcel number (14) + service (3) + country (3).
        rule(r"^%[0-9A-Z]{7}([0-9]{14})[0-9]{6}$", Dpd, &[], 100, 1),
        rule(r"^TBA[0-9]{12}$", Amazon, &[], 100, 0),
        // Amazon Logistics Germany: "DE" and ten digits, printed under the
        // address and in the DataMatrix beside it.
        rule(r"^DE[0-9]{10}$", Amazon, &[], 95, 0),
        // Amazon's package code in the DataMatrix at the bottom of the
        // label ("ST", the short code printed under it, "_001_v"): enough
        // to know the carrier when the tracking number is not read.
        rule(r"^ST[0-9A-Z]{6,12}_[0-9]{3}_[A-Z]$", Amazon, &[], 70, 0),
        rule(r"^1Z[0-9A-Z]{16}$", Ups, &[], 100, 0),
        rule(r"^JJD[0-9]{10,22}$", Dhl, &[], 100, 0),
        rule(r"^JVGL[0-9]{10,20}$", Dhl, &[], 95, 0),
        // GS1 SSCC with DHL's company prefix.
        rule(r"^00340434[0-9]{12}$", Dhl, &[], 95, 0),
        rule(r"^340434[0-9]{12}$", Dhl, &[], 90, 0),
        rule(r"^H[0-9]{19,20}$", Hermes, &[], 95, 0),
        rule(r"^H[0-9A-Z]{15,20}$", Hermes, &[], 80, 0),
        // UPU S10 letters and small parcels; ...DE is Deutsche Post.
        rule(r"^[A-Z]{2}[0-9]{9}DE$", Post, &[Dhl], 90, 0),
        rule(r"^[A-Z]{2}[0-9]{9}[A-Z]{2}$", Post, &[], 70, 0),
        // Letters: the hex of a binary franking DataMatrix, or the printed
        // 20-digit franking ID typed in (Dialogpost).
        rule(r"^DP[0-9A-F]{8,40}$", Post, &[], 75, 0),
        // Below the SSCC rule: 20 digits alone are more likely an SSCC.
        rule(r"^[0-9A-F]{20}$", Post, &[], 40, 0),
        // GS1 routing code (AI 403) on Deutsche Post letters: no tracking
        // number, but it says who carries it. The franking code wins.
        rule(r"^403[0-9]{5,}\+[0-9]+$", Post, &[], 35, 0),
        // Other GS1 SSCCs: some carrier, but which one the code does not say.
        rule(r"^00[0-9]{18}$", Other, &[Dhl, Gls, Dpd], 45, 0),
        // DHL Paket's 12-digit number (Identcode).
        rule(r"^[0-9]{12}$", Dhl, &[Gls], 60, 0),
        rule(r"^[0-9]{20}$", Dhl, &[], 50, 0),
        // 14 digits: Hermes and DPD parcel numbers, but also DHL's routing code.
        rule(r"^[0-9]{14}$", Hermes, &[Dpd, Gls], 40, 0),
        rule(r"^[0-9]{11}$", Gls, &[Dhl], 40, 0),
        rule(r"^[0-9A-Z]{10,30}$", Other, &[], 20, 0),
    ]
});

/// Score one scanned code.
pub fn classify(raw: &str) -> Classification {
    let code = normalize(raw);
    for rule in RULES.iter() {
        if let Some(caps) = rule.pattern.captures(&code) {
            let tracking = caps
                .get(rule.group)
                .map_or(code.as_str(), |m| m.as_str())
                .to_owned();
            return Classification {
                tracking,
                carrier: rule.carrier,
                alternatives: rule.alternatives.to_vec(),
                score: rule.score,
                raw: raw.to_owned(),
            };
        }
    }
    // URLs, 2D payloads and anything else: keep it, but only as a last resort.
    let score = if code.len() > 40 || code.contains("://") {
        1
    } else {
        10
    };
    Classification {
        tracking: code.chars().take(64).collect(),
        carrier: Carrier::Other,
        alternatives: Vec::new(),
        score,
        raw: raw.to_owned(),
    }
}

/// The likeliest tracking number among the codes seen on one label.
/// `seen` counts how often the scanner read each code: ties go to the
/// steadier read.
pub fn best<'a>(codes: impl IntoIterator<Item = (&'a str, u32)>) -> Vec<Classification> {
    let mut scored: Vec<(Classification, u32)> = Vec::new();
    for (raw, seen) in codes {
        let c = classify(raw);
        if c.tracking.is_empty() {
            continue;
        }
        match scored.iter_mut().find(|(o, _)| o.tracking == c.tracking) {
            Some((existing, count)) => {
                *count += seen;
                if c.score > existing.score {
                    *existing = c;
                }
            }
            None => scored.push((c, seen)),
        }
    }
    scored.sort_by(|(a, an), (b, bn)| b.score.cmp(&a.score).then(bn.cmp(an)));
    scored.into_iter().map(|(c, _)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carrier(raw: &str) -> (Carrier, String, u8) {
        let c = classify(raw);
        (c.carrier, c.tracking, c.score)
    }

    #[test]
    fn recognises_carriers() {
        assert_eq!(carrier("TBA123456789012").0, Carrier::Amazon);
        assert_eq!(carrier("1Z999AA10123456784").0, Carrier::Ups);
        assert_eq!(carrier("JJD000390007800000001").0, Carrier::Dhl);
        assert_eq!(carrier("00340434161094012345").0, Carrier::Dhl);
        assert_eq!(carrier("(00)340434161094012345").1, "00340434161094012345");
        assert_eq!(carrier("H1000000000000000001").0, Carrier::Hermes);
        assert_eq!(carrier("RR123456789DE").0, Carrier::Post);
        assert_eq!(carrier("1234 5678 9012").0, Carrier::Dhl);
    }

    #[test]
    fn dpd_label_barcode_yields_parcel_number() {
        let (c, tracking, score) = carrier("%006315001234567890123101276");
        assert_eq!(c, Carrier::Dpd);
        assert_eq!(tracking, "01234567890123");
        assert_eq!(score, 100);
    }

    #[test]
    fn urls_and_long_payloads_rank_last() {
        assert_eq!(carrier("https://example.org/x?y=1").2, 1);
        assert_eq!(carrier(&"A1".repeat(40)).2, 1);
    }

    #[test]
    fn dhl_identcode_beats_routing_code() {
        // A DHL label: 14-digit Leitcode and the 12-digit Identcode.
        let ranked = best([("12345123456789", 5), ("340434112233", 2)]);
        assert_eq!(ranked[0].tracking, "340434112233");
        assert_eq!(ranked[0].carrier, Carrier::Dhl);
    }

    #[test]
    fn dialogpost_letters() {
        // The printed franking ID, typed in.
        let best = classify("06 2FE1 25A0 08 5000 0228");
        assert_eq!(best.carrier, Carrier::Post);
        assert_eq!(best.tracking, "062FE125A00850000228");
        assert_eq!(Carrier::Post.tracking_url(&best.tracking, None), None);
        // A binary matrix code as the scanner hands it over.
        let raw = "DEA\u{5}\u{6}\u{2f}\u{e1}\u{25}\u{a0}";
        let best = classify(raw);
        assert_eq!(best.carrier, Carrier::Post);
        assert_eq!(best.tracking, "DP05062FE125A0");
        // Its routing barcode alone, with the scanner's prefix.
        let best = classify("]C140327610589+99000909010005");
        assert_eq!(best.carrier, Carrier::Post);
        assert_eq!(Carrier::Post.tracking_url(&best.tracking, None), None);
        // Registered letters keep their tracking page.
        assert!(Carrier::Post.tracking_url("RR123456789DE", None).is_some());
    }

    #[test]
    fn amazon_logistics_label() {
        // Every code on an Amazon Logistics label: sort codes and the
        // tracking number in a DataMatrix.
        let ranked = best([
            ("$JdjNJ", 4),
            ("spLD1jkmjO5", 3),
            ("DE6160204373", 1),
            ("STJdjNJGb7_001_v", 2),
        ]);
        assert_eq!(ranked[0].tracking, "DE6160204373");
        assert_eq!(ranked[0].carrier, Carrier::Amazon);
        // Only the package code read: still Amazon.
        let ranked = best([("STnjCqsnFr_001_v", 3)]);
        assert_eq!(ranked[0].carrier, Carrier::Amazon);
    }

    #[test]
    fn merges_repeated_reads() {
        let ranked = best([("TBA123456789012", 1), ("tba 123456789012", 3), ("foo", 9)]);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].tracking, "TBA123456789012");
    }

    #[test]
    fn carrier_names_round_trip() {
        for c in Carrier::ALL {
            assert_eq!(Carrier::parse(c.as_str()), Some(c));
        }
    }

    #[test]
    fn strips_the_symbology_identifier() {
        assert_eq!(normalize("]C100340434526312469842"), "00340434526312469842");
        assert_eq!(
            normalize("]d2JJD000390012345678901"),
            "JJD000390012345678901"
        );
        let best = classify("]C100340434526312469842");
        assert_eq!(best.carrier, Carrier::Dhl);
        assert_eq!(best.tracking, "00340434526312469842");
    }
}
