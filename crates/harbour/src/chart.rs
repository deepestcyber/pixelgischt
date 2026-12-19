//! Charts as SVG, drawn by harbour (ADR 43): no script, one axis each,
//! square marks in the pixel style; each mark tells its value when
//! pointed at, through its `<title>`.

use std::fmt::Write;

use crate::pages::count;

/// The drawing's size, in its own units; it scales to the page's width.
const WIDTH: u64 = 320;
const HEIGHT: u64 = 150;
/// The plot inside it: above it the top value, left of it the 0, under
/// it the times.
const LEFT: u64 = 16;
const RIGHT: u64 = 316;
const TOP: u64 = 16;
const BOTTOM: u64 = 130;

/// How a series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A bar over each point's stretch.
    Bars,
    /// A square at each point.
    Dots,
    /// A line in steps over the points' stretches.
    Steps,
}

/// A series: its name in the legend, its class for the colour, how it is
/// drawn, and its points as (start, stretch, value), start and stretch in
/// seconds since the Unix epoch.
#[derive(Clone, Debug)]
pub struct Series<'a> {
    pub label: &'a str,
    pub class: &'a str,
    pub mark: Mark,
    pub points: Vec<(u64, u64, u64)>,
}

/// A chart of `series` from `from` to `to`, in seconds since the Unix
/// epoch, their values in `unit`; `title` names it for screen readers. A
/// legend comes with more than one series.
pub fn draw(title: &str, unit: &str, from: u64, to: u64, series: &[Series]) -> String {
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg class="chart" viewBox="0 0 {WIDTH} {HEIGHT}" role="img" aria-label="{}" shape-rendering="crispEdges">"#,
        escape(title)
    );
    let highest = series
        .iter()
        .flat_map(|s| s.points.iter().map(|p| p.2))
        .max()
        .unwrap_or(0);
    let top = nice(highest);
    let x = |at: u64| LEFT + scale(at.clamp(from, to) - from, to - from, RIGHT - LEFT);
    let y = |value: u64| BOTTOM - scale(value.min(top), top, BOTTOM - TOP);
    // The axis: the baseline and the top, with their values; the top's
    // over its line, so that it fits however long.
    let _ = write!(
        svg,
        r#"<path class="grid" d="M{LEFT} {TOP}H{RIGHT}M{LEFT} {BOTTOM}H{RIGHT}"/><text class="axis" x="{LEFT}" y="{}">{}</text><text class="axis" x="{}" y="{}" text-anchor="end">0</text>"#,
        TOP - 4,
        escape(&format!("{} {unit}", round(top))),
        LEFT - 4,
        BOTTOM + 3,
    );
    let middle = from + (to - from) / 2;
    for (at, anchor) in [(from, "start"), (middle, "middle"), (to, "end")] {
        let _ = write!(
            svg,
            r#"<text class="axis" x="{}" y="{}" text-anchor="{anchor}">{}</text>"#,
            x(at),
            BOTTOM + 12,
            clock(at)
        );
    }
    if highest == 0 && series.iter().all(|s| s.points.is_empty()) {
        let _ = write!(
            svg,
            r#"<text class="axis" x="{}" y="{}" text-anchor="middle">nothing yet</text>"#,
            (LEFT + RIGHT) / 2,
            (TOP + BOTTOM) / 2
        );
    }
    for s in series {
        let class = escape(s.class);
        match s.mark {
            Mark::Bars => {
                for &(start, stretch, value) in &s.points {
                    let (left, right) = (x(start), x(start + stretch));
                    // A gap of a unit between bars.
                    let width = right.saturating_sub(left).saturating_sub(1).max(1);
                    let _ = write!(
                        svg,
                        r#"<rect class="{class}" x="{left}" y="{}" width="{width}" height="{}"><title>{}</title></rect>"#,
                        y(value),
                        BOTTOM - y(value),
                        tell(start, value, unit)
                    );
                }
            }
            Mark::Dots => {
                for &(at, _, value) in &s.points {
                    let _ = write!(
                        svg,
                        r#"<rect class="{class}" x="{}" y="{}" width="5" height="5"><title>{}</title></rect>"#,
                        x(at).saturating_sub(2),
                        y(value).saturating_sub(2),
                        tell(at, value, unit)
                    );
                }
            }
            Mark::Steps => {
                // One line through stretches that follow each other.
                let mut d = String::new();
                let mut end = None;
                for &(start, stretch, value) in &s.points {
                    if end == Some(start) {
                        let _ = write!(d, "V{}", y(value));
                    } else {
                        let _ = write!(d, "M{} {}", x(start), y(value));
                    }
                    let _ = write!(d, "H{}", x(start + stretch));
                    end = Some(start + stretch);
                }
                if !d.is_empty() {
                    let _ = write!(svg, r#"<path class="{class}" d="{d}"/>"#);
                }
                for &(start, stretch, value) in &s.points {
                    // Something to point at along each step.
                    let _ = write!(
                        svg,
                        r#"<rect class="hit" x="{}" y="{}" width="{}" height="6"><title>{}</title></rect>"#,
                        x(start),
                        y(value).saturating_sub(3),
                        (x(start + stretch) - x(start)).max(1),
                        tell(start, value, unit)
                    );
                }
            }
        }
    }
    svg.push_str("</svg>");
    if series.len() > 1 {
        svg.push_str(r#"<ul class="legend">"#);
        for s in series {
            let _ = write!(
                svg,
                r#"<li><span class="key {}"></span>{}</li>"#,
                escape(s.class),
                escape(s.label)
            );
        }
        svg.push_str("</ul>");
    }
    svg
}

/// `part` of `whole`, as a share of `length`.
fn scale(part: u64, whole: u64, length: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    u64::try_from(u128::from(part) * u128::from(length) / u128::from(whole)).unwrap_or(length)
}

/// The least round number that is `n` or more: 1, 1.5, 2, 2.5, 3, 4, 5, 6
/// or 8 times a power of ten, so that the highest value fills most of the
/// plot; 1 for nothing.
fn nice(n: u64) -> u64 {
    let n = u128::from(n.max(1));
    let mut power = 1u128;
    loop {
        for tenths in [10, 15, 20, 25, 30, 40, 50, 60, 80] {
            let top = power * tenths;
            if top.is_multiple_of(10) && top / 10 >= n {
                return u64::try_from(top / 10).unwrap_or(u64::MAX);
            }
        }
        power *= 10;
    }
}

/// A round top, short and without zeros after the point: 500, 1.5 k,
/// 100 M.
fn round(n: u64) -> String {
    let text = count(n);
    match text.split_once(' ') {
        Some((number, unit)) if number.contains('.') => {
            let number = number.trim_end_matches('0').trim_end_matches('.');
            format!("{number} {unit}")
        }
        _ => text,
    }
}

/// The time of day of `at`, in seconds since the Unix epoch: HH:MM, UTC.
pub fn clock(at: u64) -> String {
    let day = at % 86_400;
    format!("{:02}:{:02}", day / 3600, day % 3600 / 60)
}

/// What a mark tells when pointed at.
fn tell(at: u64, value: u64, unit: &str) -> String {
    escape(&format!("{} UTC: {} {unit}", clock(at), count(value)))
}

/// `text`, fit to stand in SVG.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_765_000_800; // 06:00 UTC

    #[test]
    fn bars_fill_their_stretch_up_to_their_value() {
        let svg = draw(
            "Pixels",
            "px/s",
            T,
            T + 3600,
            &[Series {
                label: "pixels",
                class: "sent",
                mark: Mark::Bars,
                points: vec![(T, 60, 500), (T + 1800, 60, 1000)],
            }],
        );
        assert!(
            svg.starts_with(
                r#"<svg class="chart" viewBox="0 0 320 150" role="img" aria-label="Pixels""#
            ),
            "{svg}"
        );
        // The top is the next round number: 1000.
        assert!(svg.contains(">1 k px/s</text>"), "{svg}");
        // The first bar at the left, half as high as the plot.
        assert!(svg.contains(r#"<rect class="sent" x="16" y="73" width="4" height="57"><title>06:00 UTC: 500 px/s</title></rect>"#), "{svg}");
        // The second in the middle, as high as the plot.
        assert!(
            svg.contains(
                r#"x="166" y="16" width="4" height="114"><title>06:30 UTC: 1.0 k px/s</title>"#
            ),
            "{svg}"
        );
        assert!(
            svg.contains(">06:00</text>")
                && svg.contains(">06:30</text>")
                && svg.contains(">07:00</text>")
        );
        // One series: no legend.
        assert!(!svg.contains("legend"));
        assert!(!svg.contains("nothing yet"));
    }

    #[test]
    fn dots_and_steps_share_the_axis_and_get_a_legend() {
        let svg = draw(
            "Reach and scene",
            "px",
            T,
            T + 3600,
            &[
                Series {
                    label: "reach",
                    class: "reach",
                    mark: Mark::Dots,
                    points: vec![(T + 1800, 0, 2000)],
                },
                Series {
                    label: "scene <mean>",
                    class: "scene",
                    mark: Mark::Steps,
                    points: vec![(T, 60, 1000), (T + 60, 60, 500)],
                },
            ],
        );
        assert!(svg.contains(">2 k px</text>"), "{svg}");
        assert!(svg.contains(r#"<rect class="reach" x="164" y="14" width="5" height="5"><title>06:30 UTC: 2.0 k px</title>"#), "{svg}");
        assert!(
            svg.contains(r#"<path class="scene" d="M16 73H21V102H26"/>"#),
            "{svg}"
        );
        assert!(svg.contains("<title>06:01 UTC: 500 px</title>"), "{svg}");
        assert!(svg.ends_with(r#"<ul class="legend"><li><span class="key reach"></span>reach</li><li><span class="key scene"></span>scene &lt;mean&gt;</li></ul>"#), "{svg}");
    }

    #[test]
    fn the_top_reads_without_zeros_after_the_point() {
        let top = |value| {
            draw(
                "Pixels",
                "px/s",
                T,
                T + 3600,
                &[Series {
                    label: "pixels",
                    class: "sent",
                    mark: Mark::Bars,
                    points: vec![(T, 60, value)],
                }],
            )
        };
        for (value, label) in [
            (99_000_000, ">100 M px/s</text>"),
            (73_817_774, ">80 M px/s</text>"),
            (2_060_000, ">2.5 M px/s</text>"),
            (1_200, ">1.5 k px/s</text>"),
            (450, ">500 px/s</text>"),
        ] {
            let svg = top(value);
            assert!(svg.contains(label), "{value}: {svg}");
        }
    }

    #[test]
    fn an_empty_chart_says_so() {
        let svg = draw("Pixels", "px/s", T, T + 3600, &[]);
        assert!(svg.contains(">nothing yet</text>"));
        assert!(svg.contains(">1 px/s</text>"));
    }

    #[test]
    fn tops_are_round() {
        assert_eq!(nice(0), 1);
        assert_eq!(nice(1), 1);
        assert_eq!(nice(3), 3);
        assert_eq!(nice(7), 8);
        assert_eq!(nice(9), 10);
        assert_eq!(nice(11), 15);
        assert_eq!(nice(1001), 1500);
        assert_eq!(nice(2_060_000), 2_500_000);
        assert_eq!(nice(50_000), 50_000);
        assert_eq!(nice(73_817_774), 80_000_000);
        assert_eq!(nice(u64::MAX), u64::MAX);
        assert_eq!(clock(T + 3600 * 17 + 60 * 5 + 59), "23:05");
    }
}
