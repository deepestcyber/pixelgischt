//! harbour's public pages and the assets of every page (ADR 33): askama
//! templates in `templates/`, Pico and harbour's own stylesheet in `web/`,
//! all served by harbour itself.

use std::sync::Arc;

use askama::Template;
use axum::Router;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::IntoResponse;
use axum::routing::get;
use pixelgischt::stats::{Stats, Too};

use crate::Harbour;
use crate::displays::Display;

/// Pico, unchanged; its version is in its name.
const PICO: &str = include_str!("../web/pico-2.1.1.min.css");

/// harbour's own styles, on top of Pico.
const HARBOUR_CSS: &str = include_str!("../web/harbour.css");

/// A hash of [`HARBOUR_CSS`], in its URL, so that browsers may keep it
/// until it changes.
pub const HARBOUR_CSS_VERSION: u64 = fnv1a(HARBOUR_CSS.as_bytes());

/// FNV-1a, 64 bits: enough to tell versions of a file apart.
const fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

/// The fonts of 40C3's style guide: Jersey 10 (OFL) for headings, Hack
/// (MIT, Bitstream Vera) for the text; their licences are beside them.
const FONTS: [(&str, &[u8]); 3] = [
    (
        "jersey-10-latin-400-normal.woff2",
        include_bytes!("../web/fonts/jersey-10-latin-400-normal.woff2"),
    ),
    (
        "Hack-Regular.woff2",
        include_bytes!("../web/fonts/Hack-Regular.woff2"),
    ),
    (
        "Hack-Bold.woff2",
        include_bytes!("../web/fonts/Hack-Bold.woff2"),
    ),
];

/// What does not change under its URL may be kept a year.
const KEEP: &str = "public, max-age=31536000, immutable";

/// The assets' routes.
pub(crate) fn routes() -> Router<Arc<Harbour>> {
    let mut router = Router::new()
        .route("/static/pico-2.1.1.min.css", get(|| async { css(PICO) }))
        .route("/static/harbour.css", get(|| async { css(HARBOUR_CSS) }));
    for (name, bytes) in FONTS {
        let font =
            move || async move { ([(CONTENT_TYPE, "font/woff2"), (CACHE_CONTROL, KEEP)], bytes) };
        router = router.route(&format!("/static/fonts/{name}"), get(font));
    }
    router
}

/// A stylesheet that does not change under its URL.
fn css(text: &'static str) -> impl IntoResponse {
    (
        [
            (CONTENT_TYPE, "text/css; charset=utf-8"),
            (CACHE_CONTROL, KEEP),
        ],
        text,
    )
}

/// The list of displays, with their titles.
#[derive(Template)]
#[template(path = "index.html")]
pub(crate) struct IndexPage {
    pub(crate) displays: Vec<Display>,
}

/// The sailors' statistics.
#[derive(Template)]
#[template(path = "stats.html")]
pub(crate) struct StatsPage {
    news: Option<News>,
}

/// What the captain said last, ready to show.
struct News {
    display: String,
    game: String,
    /// Where the game comes from, if from GitHub.
    source: Option<String>,
    /// How long it has said nothing, when that is too long.
    silence: Option<String>,
    aboard: Vec<Aboard>,
    totals: Vec<Total>,
    crew: crate::telemetry::Crew,
    refused: Vec<Refused>,
}

struct Aboard {
    name: String,
    /// None for a sailor in no gang.
    gang: Option<String>,
    version: String,
    since: String,
    pixels: String,
    bytes: String,
    sprites: u32,
}

/// A sailor the captain refused for its version (ADR 39).
struct Refused {
    name: String,
    version: String,
    /// What its operator can do about it.
    why: &'static str,
    ago: String,
}

struct Total {
    name: String,
    gang: Option<String>,
    display: String,
    sessions: u32,
    pixels: String,
    bytes: String,
    first: String,
    last: String,
}

/// `totals`, the most pixels first; the captain sends those counted last
/// first.
fn by_pixels(totals: &[pixelgischt::stats::Total]) -> Vec<&pixelgischt::stats::Total> {
    let mut sorted: Vec<_> = totals.iter().collect();
    sorted.sort_by_key(|t| std::cmp::Reverse(t.pixels));
    sorted
}

/// A sailor's gang to show: none for an empty one.
fn gang(gang: &str) -> Option<String> {
    (!gang.is_empty()).then(|| gang.to_string())
}

/// The statistics page for `latest`, the statistics and their age in
/// seconds, at `now` in seconds since the Unix epoch.
pub(crate) fn stats_page(latest: Option<(Arc<Stats>, u64)>, now: u64) -> StatsPage {
    let news = latest.map(|(stats, age)| News {
        display: stats.display.clone(),
        game: stats.game.clone().unwrap_or_else(|| "nothing".into()),
        source: stats.game.as_ref().and(stats.source.clone()),
        silence: (age >= crate::STALE.as_secs()).then(|| span(age)),
        crew: crate::telemetry::crew(&stats.numbers, age),
        aboard: stats
            .sailors
            .iter()
            .map(|s| Aboard {
                name: s.name.clone(),
                gang: gang(&s.gang),
                version: crate::telemetry::version(&s.software, s.protocol),
                since: span(now.saturating_sub(s.since)),
                pixels: count(s.pixels_per_second),
                bytes: count(s.bytes_per_second),
                sprites: s.sprites,
            })
            .collect(),
        totals: by_pixels(&stats.totals)
            .into_iter()
            .map(|t| Total {
                name: t.name.clone(),
                gang: gang(&t.gang),
                display: t.display.clone(),
                sessions: t.sessions,
                pixels: count(t.pixels),
                bytes: count(t.bytes),
                first: span(now.saturating_sub(t.first)),
                last: span(now.saturating_sub(t.last)),
            })
            .collect(),
        refused: stats
            .refused
            .iter()
            .map(|r| Refused {
                name: r.name.clone(),
                version: crate::telemetry::version(&r.software, r.protocol),
                why: match r.too {
                    Too::Old => "too old for this captain: update the sailor",
                    Too::New => "too new for this captain: it logs in once the captain is updated",
                },
                ago: span(now.saturating_sub(r.at)),
            })
            .collect(),
    });
    StatsPage { news }
}

/// A count, short: 950, 12.3 k, 4.56 M, 7.89 G.
pub(crate) fn count(n: u64) -> String {
    let n = n as f64;
    match n {
        n if n < 1e3 => format!("{n}"),
        n if n < 1e6 => format!("{:.1} k", n / 1e3),
        n if n < 1e9 => format!("{:.2} M", n / 1e6),
        n if n < 1e12 => format!("{:.2} G", n / 1e9),
        n => format!("{:.2} T", n / 1e12),
    }
}

/// A span of `seconds`, roughly: 42 s, 5 min, 3 h 20 min, 2 d 4 h.
pub(crate) fn span(seconds: u64) -> String {
    let (m, h, d) = (seconds / 60, seconds / 3600, seconds / 86400);
    match seconds {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{m} min"),
        s if s < 86400 => format!("{h} h {} min", m % 60),
        _ => format!("{d} d {} h", h % 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::stats::{Refused, Sailor, Total as Totals};

    fn render(latest: Option<(Arc<Stats>, u64)>, now: u64) -> String {
        stats_page(latest, now).render().unwrap()
    }

    #[test]
    fn the_stats_page_shows_what_came_and_escapes_it() {
        let empty = render(None, 0);
        assert!(empty.contains("No news from the captain yet."));
        let stats = Stats {
            sailing: "0123456789abcdef".into(),
            version: "0.1.0".into(),
            display: "hall".into(),
            game: Some("<Pirates & co>".into()),
            source: Some("anna/games/pirates@0123456".into()),
            sailors: vec![Sailor {
                name: "anna".into(),
                gang: "galley".into(),
                protocol: 1,
                software: "0.1.0".into(),
                since: 1000,
                pixels_per_second: 12_345,
                bytes_per_second: 250_000,
                sprites: 3,
            }],
            totals: vec![
                Totals {
                    display: "hall".into(),
                    name: "bo".into(),
                    gang: String::new(),
                    pixels: 1_000,
                    bytes: 20_000,
                    sessions: 0,
                    first: 0,
                    last: 1000,
                },
                Totals {
                    display: "hall".into(),
                    name: "anna".into(),
                    gang: "galley".into(),
                    pixels: 4_560_000,
                    bytes: 91_200_000,
                    sessions: 1,
                    first: 0,
                    last: 1000,
                },
            ],
            numbers: pixelgischt::stats::Numbers {
                scene: 42_000,
                rate: 812_345,
                reach: Some(pixelgischt::telemetry::Reach::Less(256)),
                sounded: Some(55),
                sailors: 3,
                pixels: 2_073_600,
            },
            refused: vec![
                Refused {
                    name: "cy".into(),
                    protocol: 2,
                    software: "0.2.0".into(),
                    too: Too::New,
                    at: 1000 + 3600,
                },
                Refused {
                    name: "dee".into(),
                    protocol: 0,
                    software: "0.0.9".into(),
                    too: Too::Old,
                    at: 1000 + 3125,
                },
            ],
            voyages: Vec::new(),
            soundings: Vec::new(),
        };
        let page = render(Some((Arc::new(stats.clone()), 5)), 1000 + 3725);
        assert!(
            page.contains("&#60;Pirates &#38; co&#62;")
                || page.contains("&lt;Pirates &amp; co&gt;"),
            "{page}"
        );
        assert!(!page.contains("<Pirates"));
        assert!(
            page.contains("<small>from anna/games/pirates@0123456</small>"),
            "{page}"
        );
        assert!(page.contains("<header>anna</header>"), "{page}");
        for fact in [
            "<dt>For</dt><dd>1 h 2 min</dd>",
            "<dt>Pixels/s</dt><dd>12.3 k</dd>",
            "<dt>Bytes/s</dt><dd>250.0 k</dd>",
            "<dt>Sprites</dt><dd>3</dd>",
            "<dt>Pixels</dt><dd>4.56 M</dd>",
            "<dt>Gang</dt><dd>galley</dd>",
            "<dt>On</dt><dd>hall, 1 logged in</dd>",
            "<h2>Since the captain started</h2>",
            "<dt>Bytes</dt><dd>91.20 M</dd>",
            r#"<dt>Scene</dt><dd><span class="warn">42.0 k px</span></dd>"#,
            "<dt>Crew</dt><dd>812.3 k px/s, 3 sailors</dd>",
            "<dt>Reach</dt><dd>under 256 px (&#60;1 %)</dd>",
            "<dt>Sounded</dt><dd>1 min ago</dd>",
            "<dt>Version</dt><dd>0.1.0, protocol 1</dd>",
            "<h2>Refused</h2>",
            "<header>cy</header>",
            "<dt>Version</dt><dd>0.2.0, protocol 2</dd>",
            "it logs in once the captain is updated",
            "<dt>Last tried</dt><dd>2 min ago</dd>",
            "<header>dee</header>",
            "too old for this captain: update the sailor",
            "<dt>Last tried</dt><dd>10 min ago</dd>",
        ] {
            assert!(page.contains(fact), "{fact}: {page}");
        }
        // The most pixels first, whatever order they came in.
        let since = page.find("Since the captain started").unwrap();
        let (anna, bo) = (
            page[since..].find("<header>anna</header>").unwrap(),
            page[since..].find("<header>bo</header>").unwrap(),
        );
        assert!(anna < bo, "{page}");
        assert!(!page.contains("No news for"));
        let stale = render(Some((Arc::new(stats), 90)), 0);
        assert!(stale.contains("No news for 1 min."));
        let idle = render(Some((Arc::new(Stats::default()), 0)), 0);
        assert!(idle.contains("<dt>Game</dt><dd>nothing</dd>"));
        assert!(idle.contains("<dt>Scene</dt><dd>0 px</dd>"), "{idle}");
        assert!(idle.contains("<dt>Reach</dt><dd>–</dd>"));
        assert!(idle.contains("No sailor is logged in."));
        assert!(!idle.contains("Refused"));
        assert!(idle.contains("Nothing sent yet."));
    }

    #[test]
    fn the_index_shows_each_display_with_its_description_as_text() {
        let display = |name: &str, title: &str, description: &str| Display {
            name: name.into(),
            installation: 1,
            address: "10.0.0.5:1337".into(),
            title: title.into(),
            description: description.into(),
        };
        let page = IndexPage {
            displays: vec![
                display("foyer", "Foyer", "Left <b>of</b>\nthe stairs."),
                display("hall", "Hall", ""),
            ],
        }
        .render()
        .unwrap();
        assert!(page.contains("<a href=\"/d/foyer\">Foyer</a>"), "{page}");
        assert!(page.contains("<a href=\"/d/hall\" role=\"button\">Play</a>"));
        assert!(
            page.contains(
                "<p class=\"description\">Left &#60;b&#62;of&#60;/b&#62;\nthe stairs.</p>"
            ),
            "{page}"
        );
        // No description, no empty paragraph; the address is not shown.
        assert_eq!(page.matches("class=\"description\"").count(), 1);
        assert!(!page.contains("10.0.0.5"));
        let empty = IndexPage { displays: vec![] }.render().unwrap();
        assert!(empty.contains("No display yet."));
    }

    #[test]
    fn counts_and_spans_read_short() {
        assert_eq!(count(950), "950");
        assert_eq!(count(12_345), "12.3 k");
        assert_eq!(count(4_560_000), "4.56 M");
        assert_eq!(count(7_890_000_000), "7.89 G");
        assert_eq!(count(2_000_000_000_000), "2.00 T");
        assert_eq!(span(42), "42 s");
        assert_eq!(span(300), "5 min");
        assert_eq!(span(3600 * 3 + 1200), "3 h 20 min");
        assert_eq!(span(86400 * 2 + 3600 * 4), "2 d 4 h");
    }

    #[test]
    fn the_stylesheets_version_follows_its_text() {
        assert_eq!(HARBOUR_CSS_VERSION, fnv1a(HARBOUR_CSS.as_bytes()));
        assert_ne!(fnv1a(b"a{}"), fnv1a(b"b{}"));
    }
}
