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
    /// Today's date goes into the postmark.
    pub now: Timestamp,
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

/// Average glyph width of both font families, in font sizes, with some slack.
const GLYPH: f64 = 0.46;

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

/// Sizes and positions of the page, in pixels.
struct Layout {
    margin: f64,
    stamp_y: f64,
    stamp_r: f64,
    title_y: f64,
    title_size: f64,
    title_max: usize,
    subtitle_y: f64,
    subtitle_size: f64,
    rule_y: f64,
    rule_height: f64,
    /// The footer's baseline above the "Stand" line's; 0 puts both on one line.
    footer_raise: f64,
    /// From the bottom margin up to the footer's line.
    footer_height: f64,
    footer_line: f64,
    footer_size: f64,
    updated_size: f64,
    empty_title: f64,
    empty_text: f64,
    empty_gap: f64,
    more_y: f64,
    more_size: f64,
    row: Row,
    /// How much rows may grow when few neighbours are waiting.
    max_zoom: f64,
}

/// One neighbour's line; the y values count from its top.
struct Row {
    height: f64,
    name_y: f64,
    name_size: f64,
    detail_y: f64,
    detail_size: f64,
    badge_y: f64,
    badge_width: f64,
    badge_height: f64,
    badge_radius: f64,
    badge_stroke: f64,
    count_y: f64,
    count_size: f64,
    word_y: f64,
    word_size: f64,
    line: f64,
}

impl Row {
    fn scaled(&self, k: f64) -> Self {
        Self {
            height: self.height * k,
            name_y: self.name_y * k,
            name_size: self.name_size * k,
            detail_y: self.detail_y * k,
            detail_size: self.detail_size * k,
            badge_y: self.badge_y * k,
            badge_width: self.badge_width * k,
            badge_height: self.badge_height * k,
            badge_radius: self.badge_radius * k,
            badge_stroke: self.badge_stroke * k,
            count_y: self.count_y * k,
            count_size: self.count_size * k,
            word_y: self.word_y * k,
            word_size: self.word_size * k,
            line: self.line,
        }
    }
}

impl Layout {
    fn new(cw: f64, ch: f64) -> Self {
        if cw > ch {
            Self::landscape((cw / 800.0).min(ch / 480.0))
        } else if cw < 700.0 {
            Self::small_portrait((cw / 480.0).min(ch / 800.0))
        } else {
            Self::portrait(cw.min(ch * 0.74) / 1072.0)
        }
    }

    /// Drawn for a Kindle Paperwhite (1072 x 1448), read up close.
    fn portrait(u: f64) -> Self {
        // Small text stays readable on small 1-bit panels.
        let small = |px: f64, min: f64| (px * u).max(min);
        let margin = 64.0 * u;
        let stamp_r = 92.0 * u;
        Self {
            margin,
            stamp_y: margin + stamp_r,
            stamp_r,
            title_y: margin + 112.0 * u,
            title_size: 136.0 * u,
            title_max: 12,
            subtitle_y: margin + 172.0 * u,
            subtitle_size: small(34.0, 15.0),
            rule_y: margin + 2.0 * stamp_r + 36.0 * u,
            rule_height: 8.0 * u,
            footer_raise: 0.0,
            footer_height: 74.0 * u,
            footer_line: 3.0 * u,
            footer_size: small(32.0, 15.0),
            updated_size: small(28.0, 13.0),
            empty_title: 96.0 * u,
            empty_text: 36.0 * u,
            empty_gap: 70.0 * u,
            more_y: 92.0 * u,
            more_size: 44.0 * u,
            row: Row {
                height: 168.0 * u,
                name_y: 92.0 * u,
                name_size: 84.0 * u,
                // Below the name, with room for the minimum detail size.
                detail_y: 92.0 * u + (46.0 * u).max(small(32.0, 15.0) + 5.0),
                detail_size: small(32.0, 15.0),
                badge_y: 30.0 * u,
                badge_width: 150.0 * u,
                badge_height: 108.0 * u,
                badge_radius: 10.0 * u,
                badge_stroke: 4.0 * u,
                count_y: 100.0 * u,
                count_size: 72.0 * u,
                word_y: 128.0 * u,
                word_size: small(24.0, 10.0),
                line: 2.0 * u,
            },
            max_zoom: 1.0,
        }
    }

    /// Drawn for a 4.26" panel (800 x 480), read from a few steps away:
    /// large text, narrow margins, four rows.
    fn landscape(p: f64) -> Self {
        Self {
            margin: 18.0 * p,
            stamp_y: 54.0 * p,
            stamp_r: 43.0 * p,
            title_y: 62.0 * p,
            title_size: 66.0 * p,
            title_max: 16,
            subtitle_y: 92.0 * p,
            subtitle_size: 25.0 * p,
            rule_y: 104.0 * p,
            rule_height: 4.0 * p,
            footer_raise: 0.0,
            footer_height: 34.0 * p,
            footer_line: 2.0 * p,
            footer_size: 25.0 * p,
            updated_size: 21.0 * p,
            empty_title: 100.0 * p,
            empty_text: 34.0 * p,
            empty_gap: 58.0 * p,
            more_y: 52.0 * p,
            more_size: 36.0 * p,
            row: Row {
                height: 80.0 * p,
                name_y: 43.0 * p,
                name_size: 50.0 * p,
                detail_y: 69.0 * p,
                detail_size: 23.0 * p,
                badge_y: 8.0 * p,
                badge_width: 92.0 * p,
                badge_height: 64.0 * p,
                badge_radius: 6.0 * p,
                badge_stroke: 2.5 * p,
                count_y: 45.0 * p,
                count_size: 44.0 * p,
                word_y: 65.0 * p,
                word_size: 19.0 * p,
                line: 2.0 * p,
            },
            max_zoom: 1.5,
        }
    }

    /// The 4.26" panel turned upright (480 x 800), as large as `landscape`:
    /// six rows, the footer on two lines.
    fn small_portrait(p: f64) -> Self {
        Self {
            margin: 18.0 * p,
            stamp_y: 54.0 * p,
            stamp_r: 43.0 * p,
            title_y: 78.0 * p,
            title_size: 80.0 * p,
            title_max: 8,
            subtitle_y: 126.0 * p,
            subtitle_size: 28.0 * p,
            rule_y: 140.0 * p,
            rule_height: 4.0 * p,
            footer_raise: 26.0 * p,
            footer_height: 56.0 * p,
            footer_line: 2.0 * p,
            footer_size: 22.0 * p,
            updated_size: 21.0 * p,
            empty_title: 86.0 * p,
            empty_text: 25.0 * p,
            empty_gap: 50.0 * p,
            more_y: 58.0 * p,
            more_size: 30.0 * p,
            row: Row {
                height: 96.0 * p,
                name_y: 48.0 * p,
                name_size: 44.0 * p,
                detail_y: 78.0 * p,
                detail_size: 23.0 * p,
                badge_y: 12.0 * p,
                badge_width: 92.0 * p,
                badge_height: 72.0 * p,
                badge_radius: 6.0 * p,
                badge_stroke: 2.5 * p,
                count_y: 53.0 * p,
                count_size: 48.0 * p,
                word_y: 76.0 * p,
                word_size: 20.0 * p,
                line: 2.0 * p,
            },
            max_zoom: 1.5,
        }
    }
}

/// The line under a name: the carriers and since when the oldest one waits.
fn detail(g: &DisplayGroup, words: &Words, tz: &TimeZone) -> String {
    let carriers: Vec<&str> = g
        .carriers
        .split(',')
        .filter_map(Carrier::parse)
        .map(Carrier::name)
        .filter(|n| !n.is_empty())
        .collect();
    let mut detail = carriers.join(", ");
    if let Some(since) = zoned(g.oldest, tz) {
        if !detail.is_empty() {
            detail.push_str(", ");
        }
        let day = words.weekdays[since.weekday().to_monday_zero_offset() as usize];
        let _ = write!(detail, "{} {day} {}", words.since, since.strftime("%d.%m."));
    }
    detail
}

/// The page without what changes on its own: the date in the postmark and the
/// time of the last change. Equal as long as the parcels shown are the same.
pub fn content_svg(page: &Page) -> String {
    svg(&Page {
        last_change: None,
        now: Timestamp::UNIX_EPOCH,
        ..*page
    })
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
    let l = Layout::new(cw, ch);
    let m = l.margin;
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
    let now = page.now.to_zoned_datetime(page.tz.clone());
    let r = l.stamp_r;
    let u = r / 92.0;
    let pcx = cw - m - r - 150.0 * u;
    let pcy = l.stamp_y;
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
        ty = l.title_y,
        fs = l.title_size,
        t = esc(&fit(&cfg.title, l.title_max)),
    );
    if let Some(sub) = &cfg.subtitle {
        let _ = write!(
            s,
            r#"<text x="{m}" y="{sy}" font-size="{fs}" font-weight="500" fill="{grey}">{t}</text>"#,
            sy = l.subtitle_y,
            fs = l.subtitle_size,
            t = esc(&fit(sub, 34)),
        );
    }
    let rule_y = l.rule_y;
    let _ = write!(
        s,
        r#"<rect x="{m}" y="{rule_y}" width="{rw}" height="{rh}" fill="{ink}"/>"#,
        rw = cw - 2.0 * m,
        rh = l.rule_height,
    );

    // Footer.
    let footer_y = ch - m;
    let _ = write!(
        s,
        r#"<rect x="{m}" y="{fy}" width="{rw}" height="{rh}" fill="{ink}"/>"#,
        fy = footer_y - l.footer_height,
        rw = cw - 2.0 * m,
        rh = l.footer_line,
    );
    if let Some(footer) = &cfg.footer {
        let _ = write!(
            s,
            r#"<text x="{m}" y="{y}" font-size="{fs}" font-weight="600" fill="{ink}">{t}</text>"#,
            y = footer_y - l.footer_raise,
            fs = l.footer_size,
            t = esc(&fit(footer, 46)),
        );
    }
    if let Some(changed) = page.last_change.and_then(|ms| zoned(ms, page.tz)) {
        let _ = write!(
            s,
            r#"<text x="{x}" y="{footer_y}" font-size="{fs}" font-weight="500" fill="{grey}" text-anchor="end">{label} {when}</text>"#,
            x = cw - m,
            fs = l.updated_size,
            label = words.updated,
            when = changed.strftime("%d.%m. %H:%M"),
        );
    }

    // The list.
    let top = rule_y + l.rule_height;
    let bottom = footer_y - l.footer_height;
    if page.groups.is_empty() {
        let mid = top + (bottom - top) * 0.45;
        let _ = write!(
            s,
            r#"<text x="{x}" y="{mid}" text-anchor="middle" font-family="Barlow Condensed" font-weight="700" font-size="{f1}" fill="{ink}">{t}</text><text x="{x}" y="{y2}" text-anchor="middle" font-size="{f2}" font-weight="500" fill="{grey}">{d}</text>"#,
            x = cw / 2.0,
            f1 = l.empty_title,
            y2 = mid + l.empty_gap,
            f2 = l.empty_text,
            t = words.empty_title,
            d = words.empty_text,
        );
    } else {
        // The slack keeps rounding from costing a row that just fits.
        let fits = (((bottom - top) / l.row.height + 0.01).floor() as usize).max(1);
        let (shown, hidden) = if page.groups.len() > fits {
            (fits - 1, page.groups.len() - (fits - 1))
        } else {
            (page.groups.len(), 0)
        };
        let lines = shown + usize::from(hidden > 0);
        let rows: Vec<(&str, String, i64)> = page.groups[..shown]
            .iter()
            .map(|g| {
                let label = g.label.as_deref().unwrap_or(words.unassigned);
                (label, detail(g, words, page.tz), g.count)
            })
            .collect();
        // Rows grow into the free space, as long as the longest text still fits.
        let widest = rows
            .iter()
            .map(|(label, detail, _)| {
                let name = l.row.name_size * label.chars().count() as f64;
                let detail = l.row.detail_size * detail.chars().count() as f64;
                GLYPH * name.max(detail)
            })
            .fold(0.0, f64::max);
        let zoom = ((bottom - top) / (l.row.height * lines as f64))
            .min((cw - 2.0 * m) / (l.row.badge_width + widest))
            .clamp(1.0, l.max_zoom);
        let rw = l.row.scaled(zoom);
        let row = rw.height;
        for (i, (label, detail, count)) in rows.iter().enumerate() {
            let y = top + row * i as f64;
            // Count badge on the right.
            let bw = rw.badge_width;
            let bx = cw - m - bw;
            let glyphs = |size: f64| ((bx - m) / (GLYPH * size)) as usize;
            let _ = write!(
                s,
                r#"<text x="{m}" y="{ny}" font-family="Barlow Condensed" font-weight="700" font-size="{nf}" fill="{ink}">{name}</text><text x="{m}" y="{dy}" font-size="{df}" font-weight="500" fill="{grey}">{detail}</text><rect x="{bx}" y="{by}" width="{bw}" height="{bh}" rx="{br}" fill="none" stroke="{ink}" stroke-width="{bs}"/><text x="{tx}" y="{ty}" text-anchor="middle" font-family="Barlow Condensed" font-weight="700" font-size="{cf}" fill="{ink}">{count}</text><text x="{tx}" y="{wy}" text-anchor="middle" font-size="{wf}" font-weight="600" fill="{ink}">{word}</text>"#,
                ny = y + rw.name_y,
                nf = rw.name_size,
                name = esc(&fit(label, glyphs(rw.name_size))),
                dy = y + rw.detail_y,
                df = rw.detail_size,
                detail = esc(&fit(detail, glyphs(rw.detail_size))),
                by = y + rw.badge_y,
                bh = rw.badge_height,
                br = rw.badge_radius,
                bs = rw.badge_stroke,
                tx = bx + bw / 2.0,
                ty = y + rw.count_y,
                cf = rw.count_size,
                count = count,
                wy = y + rw.word_y,
                wf = rw.word_size,
                word = (words.parcels)(*count),
            );
            if i + 1 < shown || hidden > 0 {
                let _ = write!(
                    s,
                    r#"<rect x="{m}" y="{ly}" width="{lw}" height="{lh}" fill="{grey}"/>"#,
                    ly = y + row - rw.line / 2.0,
                    lw = cw - 2.0 * m,
                    lh = rw.line,
                );
            }
        }
        if hidden > 0 {
            let y = top + row * shown as f64;
            let _ = write!(
                s,
                r#"<text x="{m}" y="{ty}" font-size="{fs}" font-weight="600" fill="{ink}">{t}</text>"#,
                ty = y + l.more_y * zoom,
                fs = l.more_size * zoom,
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
            now: Timestamp::now(),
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
    fn content_ignores_the_date_and_the_change_time() {
        let config = DisplayConfig::default();
        let tz = TimeZone::get("Europe/Berlin").unwrap();
        let one = [group(Some("Müller"), 1)];
        let two = [group(Some("Müller"), 2)];
        let page = |groups, ms| Page {
            config: &config,
            groups,
            last_change: Some(ms),
            now: Timestamp::from_millisecond(ms).unwrap(),
            tz: &tz,
        };
        let (day, next) = (1_797_000_000_000, 1_797_000_000_000 + 86_400_000);
        assert_ne!(svg(&page(&one, day)), svg(&page(&one, next)));
        assert_eq!(
            content_svg(&page(&one, day)),
            content_svg(&page(&one, next))
        );
        assert_ne!(content_svg(&page(&one, day)), content_svg(&page(&two, day)));
    }

    #[test]
    fn overflow_collapses_into_more_line() {
        let groups: Vec<_> = (0..20).map(|i| group(Some(&format!("N{i}")), 1)).collect();
        let s = page_svg(&groups, 0);
        assert!(s.contains("weitere"));
    }

    /// The page of the 4.26" panel with `n` neighbours. POSTAMT_TEST_PNG_DIR
    /// keeps the images, to look at.
    fn small_panel(n: usize, rotate: u16) -> String {
        let config = DisplayConfig {
            width: 800,
            height: 480,
            rotate,
            subtitle: Some("Paketannahme bei Muster".into()),
            footer: Some("Bitte klingeln, wir geben Pakete gern heraus.".into()),
            ..DisplayConfig::default()
        };
        let names = [
            "Müller",
            "Familie Oberhuber",
            "Schneider-Lang",
            "Yıldız",
            "Weber",
            "Nowak",
            "Schulz",
        ];
        let groups: Vec<_> = names[..n].iter().map(|l| group(Some(l), 2)).collect();
        let s = svg(&Page {
            config: &config,
            groups: &groups,
            last_change: Some(1_797_000_000_000),
            now: Timestamp::now(),
            tz: &TimeZone::get("Europe/Berlin").unwrap(),
        });
        if let Ok(dir) = std::env::var("POSTAMT_TEST_PNG_DIR") {
            let file = std::path::Path::new(&dir).join(format!("r{rotate}-{n}.png"));
            std::fs::write(file, png(&s, Depth::One).unwrap()).unwrap();
        }
        s
    }

    #[test]
    fn small_landscape_fits_four_and_grows() {
        assert!(small_panel(0, 0).contains("Keine Pakete"));
        assert!(small_panel(1, 0).contains(r#"font-size="75""#));
        assert!(small_panel(2, 0).contains(r#"font-size="75""#));
        let four = small_panel(4, 0);
        assert!(four.contains(r#"font-size="50""#));
        assert!(!four.contains("weitere –"));
        assert!(small_panel(5, 0).contains("und 2 weitere –"));
    }

    #[test]
    fn small_portrait_fits_six_and_keeps_names() {
        assert!(small_panel(0, 90).contains("Keine Pakete"));
        // The rows grow, but only until a line would be cut.
        let one = small_panel(1, 90);
        assert!(!one.contains(r#"font-size="44""#));
        assert!(one.contains("DHL, Hermes, seit Fr 11.12."));
        // The long name keeps the rows from growing instead of being cut.
        assert!(small_panel(2, 90).contains(">Familie Oberhuber<"));
        assert!(!small_panel(6, 90).contains("weitere –"));
        assert!(small_panel(7, 90).contains("und 2 weitere –"));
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
