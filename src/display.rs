//! The door display: an SVG page drawn from the parcels in stock, rasterised
//! to a greyscale PNG for e-ink panels (Kindle, OpenDisplay).

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use anyhow::Context;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::carrier::Carrier;
use crate::config::DisplayConfig;
use crate::store::DisplayGroup;

pub const FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Barlow-Medium.ttf"),
    include_bytes!("../assets/fonts/Barlow-SemiBold.ttf"),
    include_bytes!("../assets/fonts/BarlowCondensed-SemiBold.ttf"),
    include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf"),
];

struct Words {
    parcels: fn(i64) -> &'static str,
    since: &'static str,
    unassigned: &'static str,
    empty_title: &'static str,
    empty_text: &'static str,
    updated: &'static str,
    more: fn(usize) -> String,
    weekdays: [&'static str; 7],
}

const DE: Words = Words {
    parcels: |n| if n == 1 { "Paket" } else { "Pakete" },
    since: "seit",
    unassigned: "Weitere Sendungen",
    empty_title: "Keine Pakete",
    empty_text: "Zurzeit liegt nichts zur Abholung bereit.",
    updated: "Stand",
    more: |n| format!("und {n} weitere – bitte klingeln"),
    weekdays: ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"],
};

const EN: Words = Words {
    parcels: |n| if n == 1 { "parcel" } else { "parcels" },
    since: "since",
    unassigned: "Other parcels",
    empty_title: "No parcels",
    empty_text: "Nothing is waiting to be picked up.",
    updated: "Updated",
    more: |n| format!("and {n} more – please ring"),
    weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
};

pub struct Page<'a> {
    pub config: &'a DisplayConfig,
    pub groups: &'a [DisplayGroup],
    /// When the stock last changed (ms); shown as "Stand".
    pub last_change: Option<i64>,
    pub tz: &'a TimeZone,
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Cut text to roughly `max` average glyphs of the font size given.
fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut = cut.trim_end().to_owned();
    cut.push('…');
    cut
}

fn zoned(ms: i64, tz: &TimeZone) -> Option<jiff::ZonedDateTime> {
    Timestamp::from_millisecond(ms)
        .ok()
        .map(|t| t.to_zoned_datetime(tz.clone()))
}

/// The postmark: a bridge stamp (Brückenstempel) with the date in its band.
pub fn postmark(
    cx: f64,
    cy: f64,
    r: f64,
    top: &str,
    date: &str,
    bottom: &str,
    ink: &str,
) -> String {
    let band = r * 0.36;
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<g fill="none" stroke="{ink}"><circle cx="{cx}" cy="{cy}" r="{r}" stroke-width="{w1}"/><circle cx="{cx}" cy="{cy}" r="{r2}" stroke-width="{w2}"/><line x1="{x1}" y1="{ya}" x2="{x2}" y2="{ya}" stroke-width="{w2}"/><line x1="{x1}" y1="{yb}" x2="{x2}" y2="{yb}" stroke-width="{w2}"/></g>"#,
        w1 = r * 0.06,
        r2 = r * 0.86,
        w2 = r * 0.035,
        x1 = cx - r * 0.86,
        x2 = cx + r * 0.86,
        ya = cy - band,
        yb = cy + band,
    );
    let _ = write!(
        s,
        r#"<g fill="{ink}" text-anchor="middle" font-family="Barlow Condensed"><text x="{cx}" y="{yt}" font-size="{ft}" font-weight="600" letter-spacing="{ls}">{top}</text><text x="{cx}" y="{yd}" font-size="{fd}" font-weight="700">{date}</text><text x="{cx}" y="{yb}" font-size="{fb}" font-weight="600">{bottom}</text></g>"#,
        yt = cy - band - r * 0.13,
        ft = r * 0.22,
        ls = r * 0.02,
        yd = cy + r * 0.15,
        fd = r * 0.42,
        yb = cy + band + r * 0.32,
        fb = r * 0.24,
        top = esc(top),
        date = esc(date),
        bottom = esc(bottom),
    );
    s
}

/// Wavy cancellation lines to the right of a postmark.
pub fn waves(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    lines: u32,
    ink: &str,
    stroke: f64,
) -> String {
    let mut s =
        format!(r#"<g fill="none" stroke="{ink}" stroke-width="{stroke}" stroke-linecap="round">"#);
    let gap = height / f64::from(lines.max(2) - 1);
    let wave = gap * 0.9;
    let amp = gap * 0.28;
    for i in 0..lines {
        let ly = y + gap * f64::from(i);
        let mut d = format!("M{x:.1} {ly:.1}");
        let mut cx = x;
        let mut up = true;
        while cx < x + width {
            let half = wave / 2.0;
            let peak = if up { ly - amp } else { ly + amp };
            let _ = write!(
                d,
                " Q{:.1} {:.1} {:.1} {:.1}",
                cx + half / 2.0,
                peak,
                cx + half,
                ly
            );
            cx += half;
            up = !up;
        }
        let _ = write!(s, r#"<path d="{d}"/>"#);
    }
    s.push_str("</g>");
    s
}

pub fn svg(page: &Page) -> String {
    let cfg = page.config;
    let words = if cfg.language == "en" { &EN } else { &DE };
    let (w, h) = (f64::from(cfg.width), f64::from(cfg.height));
    // The content is laid out upright; rotation turns it onto the panel.
    let (cw, ch) = if matches!(cfg.rotate, 90 | 270) {
        (h, w)
    } else {
        (w, h)
    };
    let u = cw.min(ch * 0.74) / 1072.0;
    // Small text stays readable on small 1-bit panels.
    let small = |px: f64, min: f64| (px * u).max(min);
    let m = 64.0 * u;
    let ink = "#000";
    let grey = "#555";

    let transform = match cfg.rotate {
        90 => format!("translate({w} 0) rotate(90)"),
        180 => format!("translate({w} {h}) rotate(180)"),
        270 => format!("translate(0 {h}) rotate(-90)"),
        _ => String::new(),
    };

    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}" fill="#fff"/><g transform="{transform}" font-family="Barlow">"##
    );

    // Masthead: title and subtitle left, postmark with waves right.
    let now = Timestamp::now().to_zoned_datetime(page.tz.clone());
    let r = 92.0 * u;
    let pcx = cw - m - r - 150.0 * u;
    let pcy = m + r;
    s.push_str(&postmark(
        pcx,
        pcy,
        r,
        &cfg.title.to_uppercase(),
        &now.strftime("%d.%m.").to_string(),
        &now.strftime("%Y").to_string(),
        ink,
    ));
    s.push_str(&waves(
        pcx + r + 14.0 * u,
        pcy - r * 0.55,
        136.0 * u,
        r * 1.1,
        5,
        ink,
        5.0 * u,
    ));
    let _ = write!(
        s,
        r#"<text x="{m}" y="{ty}" font-family="Barlow Condensed" font-weight="700" font-size="{fs}" fill="{ink}">{t}</text>"#,
        ty = m + 112.0 * u,
        fs = 136.0 * u,
        t = esc(&fit(&cfg.title, 12)),
    );
    if let Some(sub) = &cfg.subtitle {
        let _ = write!(
            s,
            r#"<text x="{m}" y="{sy}" font-size="{fs}" font-weight="500" fill="{grey}">{t}</text>"#,
            sy = m + 172.0 * u,
            fs = small(34.0, 15.0),
            t = esc(&fit(sub, 34)),
        );
    }
    let rule_y = m + 2.0 * r + 36.0 * u;
    let _ = write!(
        s,
        r#"<rect x="{m}" y="{rule_y}" width="{rw}" height="{rh}" fill="{ink}"/>"#,
        rw = cw - 2.0 * m,
        rh = 8.0 * u,
    );

    // Footer.
    let footer_y = ch - m;
    let _ = write!(
        s,
        r#"<rect x="{m}" y="{fy}" width="{rw}" height="{rh}" fill="{ink}"/>"#,
        fy = footer_y - 74.0 * u,
        rw = cw - 2.0 * m,
        rh = 3.0 * u,
    );
    if let Some(footer) = &cfg.footer {
        let _ = write!(
            s,
            r#"<text x="{m}" y="{footer_y}" font-size="{fs}" font-weight="600" fill="{ink}">{t}</text>"#,
            fs = small(32.0, 15.0),
            t = esc(&fit(footer, 46)),
        );
    }
    if let Some(changed) = page.last_change.and_then(|ms| zoned(ms, page.tz)) {
        let _ = write!(
            s,
            r#"<text x="{x}" y="{footer_y}" font-size="{fs}" font-weight="500" fill="{grey}" text-anchor="end">{label} {when}</text>"#,
            x = cw - m,
            fs = small(28.0, 13.0),
            label = words.updated,
            when = changed.strftime("%d.%m. %H:%M"),
        );
    }

    // The list.
    let top = rule_y + 8.0 * u;
    let bottom = footer_y - 74.0 * u;
    if page.groups.is_empty() {
        let mid = top + (bottom - top) * 0.45;
        let _ = write!(
            s,
            r#"<text x="{x}" y="{mid}" text-anchor="middle" font-family="Barlow Condensed" font-weight="700" font-size="{f1}" fill="{ink}">{t}</text><text x="{x}" y="{y2}" text-anchor="middle" font-size="{f2}" font-weight="500" fill="{grey}">{d}</text>"#,
            x = cw / 2.0,
            f1 = 96.0 * u,
            y2 = mid + 70.0 * u,
            f2 = 36.0 * u,
            t = words.empty_title,
            d = words.empty_text,
        );
    } else {
        let row = 168.0 * u;
        let fits = (((bottom - top) / row).floor() as usize).max(1);
        let (shown, hidden) = if page.groups.len() > fits {
            (fits - 1, page.groups.len() - (fits - 1))
        } else {
            (page.groups.len(), 0)
        };
        for (i, g) in page.groups.iter().take(shown).enumerate() {
            let y = top + row * i as f64;
            let label = g.label.as_deref().unwrap_or(words.unassigned);
            let carriers: Vec<&str> = g
                .carriers
                .split(',')
                .filter_map(Carrier::parse)
                .map(Carrier::name)
                .filter(|n| !n.is_empty())
                .collect();
            let mut detail = carriers.join(", ");
            if let Some(since) = zoned(g.oldest, page.tz) {
                if !detail.is_empty() {
                    detail.push_str(", ");
                }
                let day = words.weekdays[since.weekday().to_monday_zero_offset() as usize];
                let _ = write!(detail, "{} {day} {}", words.since, since.strftime("%d.%m."));
            }
            // Count badge on the right.
            let bw = 150.0 * u;
            let bx = cw - m - bw;
            let _ = write!(
                s,
                r#"<text x="{m}" y="{ny}" font-family="Barlow Condensed" font-weight="700" font-size="{nf}" fill="{ink}">{name}</text><text x="{m}" y="{dy}" font-size="{df}" font-weight="500" fill="{grey}">{detail}</text><rect x="{bx}" y="{by}" width="{bw}" height="{bh}" rx="{br}" fill="none" stroke="{ink}" stroke-width="{bs}"/><text x="{tx}" y="{ty}" text-anchor="middle" font-family="Barlow Condensed" font-weight="700" font-size="{cf}" fill="{ink}">{count}</text><text x="{tx}" y="{wy}" text-anchor="middle" font-size="{wf}" font-weight="600" fill="{ink}">{word}</text>"#,
                ny = y + 92.0 * u,
                nf = 84.0 * u,
                name = esc(&fit(label, 20)),
                // Below the name, with room for the minimum detail size.
                dy = y + 92.0 * u + (46.0 * u).max(small(32.0, 15.0) + 5.0),
                df = small(32.0, 15.0),
                detail = esc(&fit(&detail, 40)),
                by = y + 30.0 * u,
                bh = 108.0 * u,
                br = 10.0 * u,
                bs = 4.0 * u,
                tx = bx + bw / 2.0,
                ty = y + 100.0 * u,
                cf = 72.0 * u,
                count = g.count,
                wy = y + 128.0 * u,
                wf = small(24.0, 10.0),
                word = (words.parcels)(g.count),
            );
            if i + 1 < shown || hidden > 0 {
                let _ = write!(
                    s,
                    r#"<rect x="{m}" y="{ly}" width="{lw}" height="{lh}" fill="{grey}"/>"#,
                    ly = y + row - 1.0 * u,
                    lw = cw - 2.0 * m,
                    lh = 2.0 * u,
                );
            }
        }
        if hidden > 0 {
            let y = top + row * shown as f64;
            let _ = write!(
                s,
                r#"<text x="{m}" y="{ty}" font-size="{fs}" font-weight="600" fill="{ink}">{t}</text>"#,
                ty = y + 92.0 * u,
                fs = 44.0 * u,
                t = esc(&(words.more)(hidden)),
            );
        }
    }

    s.push_str("</g></svg>");
    s
}

fn fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        for font in FONTS {
            db.load_font_data(font.to_vec());
        }
        db.set_sans_serif_family("Barlow");
        Arc::new(db)
    })
    .clone()
}

/// Bits per pixel of the PNG: 8 (greyscale), 4 (16 levels) or 1 (black and white).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Eight,
    Four,
    One,
}

impl Depth {
    pub fn parse(value: Option<u8>) -> Option<Self> {
        match value {
            None | Some(8) => Some(Self::Eight),
            Some(4) => Some(Self::Four),
            Some(1) => Some(Self::One),
            _ => None,
        }
    }
}

pub fn png(svg: &str, depth: Depth) -> anyhow::Result<Vec<u8>> {
    use resvg::{tiny_skia, usvg};

    let font = usvg::FontdbResolver::new(fontdb);
    let resolvers = usvg::Resolvers {
        font: &font,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers)
        .context("parsing the display SVG")?;
    let size = tree.size().to_int_size();
    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height())
        .context("allocating the display image")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());

    // Luma from the (opaque) RGBA pixels.
    let luma: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8
        })
        .collect();

    let (bits, data) = match depth {
        Depth::Eight => (png::BitDepth::Eight, luma),
        Depth::Four => (png::BitDepth::Four, pack(&luma, size.width() as usize, 4)),
        Depth::One => (png::BitDepth::One, pack(&luma, size.width() as usize, 1)),
    };

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, size.width(), size.height());
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(bits);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&data)?;
    }
    Ok(out)
}

/// Quantise 8-bit luma to `bits` per pixel, packed MSB-first per row.
fn pack(luma: &[u8], width: usize, bits: u8) -> Vec<u8> {
    let per_byte = 8 / bits as usize;
    let levels = (1u16 << bits) - 1;
    let row_bytes = width.div_ceil(per_byte);
    let mut out = Vec::with_capacity(row_bytes * luma.len() / width);
    for row in luma.chunks_exact(width) {
        let mut packed = vec![0u8; row_bytes];
        for (x, &v) in row.iter().enumerate() {
            let q = if bits == 1 {
                u8::from(v >= 128)
            } else {
                ((u16::from(v) * levels + 127) / 255) as u8
            };
            let shift = 8 - bits as usize * (x % per_byte + 1);
            packed[x / per_byte] |= q << shift;
        }
        out.extend_from_slice(&packed);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_svg(groups: &[DisplayGroup], rotate: u16) -> String {
        let config = DisplayConfig {
            rotate,
            subtitle: Some("bei Schmitt <EG>".into()),
            footer: Some("Bitte klingeln".into()),
            ..DisplayConfig::default()
        };
        let tz = TimeZone::get("Europe/Berlin").unwrap();
        svg(&Page {
            config: &config,
            groups,
            last_change: Some(1_797_000_000_000),
            tz: &tz,
        })
    }

    fn group(label: Option<&str>, count: i64) -> DisplayGroup {
        DisplayGroup {
            label: label.map(Into::into),
            count,
            oldest: 1_797_000_000_000,
            carriers: "dhl,hermes".into(),
        }
    }

    #[test]
    fn renders_list_and_escapes() {
        let s = page_svg(&[group(Some("Müller & Co"), 2), group(None, 1)], 0);
        assert!(s.contains("Müller &amp; Co"));
        assert!(s.contains(">Pakete<"));
        assert!(s.contains("Weitere Sendungen"));
        assert!(s.contains("DHL, Hermes"));
        assert!(s.contains("&lt;EG&gt;"));
        let png = png(&s, Depth::Eight).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn overflow_collapses_into_more_line() {
        let groups: Vec<_> = (0..20).map(|i| group(Some(&format!("N{i}")), 1)).collect();
        let s = page_svg(&groups, 0);
        assert!(s.contains("weitere"));
    }

    #[test]
    fn rotation_swaps_layout() {
        let s = page_svg(&[], 90);
        assert!(s.contains("rotate(90)"));
        assert!(s.contains("Keine Pakete"));
        for depth in [Depth::One, Depth::Four] {
            assert!(png(&s, depth).is_ok());
        }
    }

    #[test]
    fn packs_bits() {
        assert_eq!(
            pack(&[255, 0, 255, 0, 255, 0, 255, 0, 255], 9, 1),
            vec![0b1010_1010, 0b1000_0000]
        );
        assert_eq!(pack(&[255, 0, 136], 3, 4), vec![0xF0, 0x80]);
    }
}
