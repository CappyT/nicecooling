//! The image of the History chart: the shapes of the chart layout as one SVG document of
//! 1920 x 1080 px (`docs/ui/screens/history.md`, "Image").

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::Path;

use gpui::{Hsla, Rgba};
use resvg::usvg::fontdb::{Database, Family, Query};
use resvg::{tiny_skia, usvg};

use crate::history::csv::system_offset;
use crate::history::export::{create_part, proposed_name};
use crate::history::views::SeriesColor;
use crate::i18n::Locale;
use crate::icons::NcIcon;
use crate::model::Severity;
use crate::screens::format::{clock, date_time, unit_text};
use crate::screens::history::{
    ChartModel, HistoryModel, HistoryUi, SeriesModel, Side, series_color,
};
use crate::screens::history_layout::{
    Ink, Labels, Shape, gap_label_place, labels, layout, tick_texts,
};
use crate::screens::history_tools::range_text;
use crate::tokens::Palette;

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
/// The most points of a line: the width of a plot in px.
pub const PLOT_WIDTH: usize = 1680;
const FONTS: &str = "Adwaita Sans, Inter, sans-serif";

const MARGIN: f32 = 48.0;
const CONTENT: (f32, f32) = (1824.0, 984.0);
const TITLE_HEIGHT: f32 = 64.0;
/// Between two charts, and between the last chart and the legend.
const GAP: f32 = 24.0;
/// The least width of the columns of the value labels, the row over the plot with the units and the marker icons, and
/// the row of the times.
const VALUE_WIDTH: f32 = 72.0;
const UNIT_HEIGHT: f32 = 24.0;
const TIME_HEIGHT: f32 = 24.0;
const LEGEND_COLUMNS: usize = 4;
const LEGEND_WIDTH: f32 = 440.0;
const LEGEND_GAP: f32 = 21.0;
const LEGEND_ROW: f32 = 28.0;
const MARK_WIDTH: f32 = 24.0;
/// The first characters of a Note that the image shows.
const NOTE_CHARS: usize = 40;

/// The mean width of a character, as a part of the text size: the document cannot measure its
/// text. Adwaita Sans needs 0.48 to 0.54 for the texts of a legend.
const CHAR_WIDTH: f32 = 0.52;

/// The title: the name of the loaded View, or "History".
pub fn title(locale: Locale, ui: &HistoryUi) -> String {
    ui.view
        .as_ref()
        .map_or_else(|| locale.tr("nav.history"), |view| view.name.clone())
}

/// The text without the characters that an SVG document cannot hold.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// The first characters of a text, then "..." when it is longer.
fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}...", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// `fill="#rrggbb" fill-opacity="0.2"`.
fn paint(attribute: &str, color: Hsla, opacity: f32) -> String {
    let color = Rgba::from(color);
    let byte = |part: f32| (part * 255.0).round() as u8;
    format!(
        "{attribute}=\"#{:02x}{:02x}{:02x}\" {attribute}-opacity=\"{:.3}\"",
        byte(color.r),
        byte(color.g),
        byte(color.b),
        color.a * opacity
    )
}

/// The color of a Series. A custom color keeps its exact value.
fn series_paint(attribute: &str, color: SeriesColor, opacity: f32, p: &Palette) -> String {
    match color {
        SeriesColor::Custom(rgb) => {
            format!("{attribute}=\"#{rgb:06x}\" {attribute}-opacity=\"{opacity:.3}\"")
        }
        SeriesColor::Series(_) => paint(attribute, series_color(color, p), opacity),
    }
}

fn ink_paint(attribute: &str, ink: Ink, opacity: f32, p: &Palette) -> String {
    let color = match ink {
        Ink::Series(color) => return series_paint(attribute, color, opacity, p),
        Ink::Grid => p.border,
        Ink::Axis => p.border_strong,
        Ink::Alarm => p.alarm,
        Ink::Warning => p.warning,
        Ink::Note => p.fg_dim,
    };
    paint(attribute, color, opacity)
}

/// The document that grows.
struct Svg<'a> {
    text: String,
    p: &'a Palette,
}

impl Svg<'_> {
    /// Add a line of the document. A write to a `String` does not fail.
    fn line(&mut self, line: std::fmt::Arguments<'_>) {
        let _ = self.text.write_fmt(line);
        self.text.push('\n');
    }

    fn label(&mut self, (x, y): (f32, f32), size: f32, anchor: &str, color: Hsla, text: &str) {
        let color = paint("fill", color, 1.0);
        self.line(format_args!(
            r#"<text x="{x}" y="{y}" font-size="{size}" text-anchor="{anchor}" {color}>{}</text>"#,
            escape(text)
        ));
    }

    /// An icon of the app of 16 px at a scale. Its files have black as the only color.
    fn icon(&mut self, name: NcIcon, (x, y): (f32, f32), size: f32, color: Hsla) {
        let file = String::from_utf8_lossy(name.file().1);
        let inner = file
            .split_once('>')
            .and_then(|(_, rest)| rest.rsplit_once("</svg>"))
            .map_or("", |(inner, _)| inner);
        // An icon has an outline or a fill.
        let style = if file.contains("stroke=") {
            format!(
                r#"fill="none" stroke-width="1.5" stroke-linejoin="round" {}"#,
                paint("stroke", color, 1.0)
            )
        } else {
            paint("fill", color, 1.0)
        };
        let scale = size / 16.0;
        self.line(format_args!(
            r#"<g transform="translate({x} {y}) scale({scale})" {style}>{inner}</g>"#
        ));
    }

    fn shape(&mut self, shape: &Shape, height: f32) {
        let places = |points: &[(f32, f32)]| {
            let points: Vec<String> = points
                .iter()
                .map(|(x, y)| format!("{x:.2},{y:.2}"))
                .collect();
            points.join(" ")
        };
        match shape {
            Shape::Line {
                points,
                width,
                ink,
                dash,
            } => {
                let class = match ink {
                    Ink::Series(_) => "series",
                    Ink::Note => "note",
                    Ink::Alarm | Ink::Warning => "marker",
                    Ink::Grid | Ink::Axis => "axis",
                };
                // A pointed corner of a sharp peak goes past the value, as in `paint::trace`.
                let join = match ink {
                    Ink::Series(_) => "bevel",
                    _ => "miter",
                };
                let dash = dash.map_or_else(String::new, |(on, off)| {
                    format!(r#" stroke-dasharray="{on} {off}""#)
                });
                let color = ink_paint("stroke", *ink, 1.0, self.p);
                self.line(format_args!(
                    r#"<polyline class="{class}" points="{}" fill="none" stroke-width="{width}" stroke-linejoin="{join}"{dash} {color}/>"#,
                    places(points)
                ));
            }
            Shape::Area {
                points,
                ink,
                opacity,
            } => {
                let color = ink_paint("fill", *ink, *opacity, self.p);
                self.line(format_args!(
                    r#"<polygon class="area" points="{}" {color}/>"#,
                    places(points)
                ));
            }
            Shape::Gap { x, width } => self.line(format_args!(
                r#"<rect class="gap" x="{x}" y="0" width="{width}" height="{height}" fill="url(#gap)"/>"#
            )),
        }
    }

    /// The labels of a chart, from the upper left corner of its plot.
    fn labels(&mut self, model: &HistoryModel, labels: &Labels, size: (f32, f32), locale: Locale) {
        let (width, height) = size;
        let dim = self.p.fg_dim;
        for axis in &labels.axes {
            let (x, anchor) = match axis.side {
                Side::Left => (-8.0, "end"),
                Side::Right => (width + 8.0, "start"),
            };
            self.label((x, -14.0), 16.0, anchor, dim, &axis.unit);
            for ((y, _), text) in axis.ticks.iter().zip(tick_texts(axis, locale)) {
                self.label((x, y + 5.5), 16.0, anchor, dim, &text);
            }
        }
        let dates = model.window.1 - model.window.0 > 2 * 24 * 3600;
        let last = labels.times.len().saturating_sub(1);
        for (index, (x, t)) in labels.times.iter().enumerate() {
            let us = *t as u64 * 1_000_000;
            let text = if dates { date_time(us) } else { clock(us) };
            let anchor = match index {
                0 => "start",
                i if i == last => "end",
                _ => "middle",
            };
            self.label((*x, height + 19.0), 16.0, anchor, dim, &text);
        }
        for (marker, x) in model.markers.iter().zip(&labels.markers) {
            let (icon, color) = match marker.severity {
                Severity::Alarm => (NcIcon::Alarm, self.p.alarm),
                Severity::Warning => (NcIcon::Warn, self.p.warning),
            };
            self.icon(icon, (x - 8.0, -20.0), 16.0, color);
        }
        for (note, x) in model.notes.iter().zip(&labels.notes) {
            let text = cut(&note.text, NOTE_CHARS);
            let wide = text.chars().count() as f32 * 16.0 * CHAR_WIDTH + 28.0;
            let y = height - 8.0;
            if x + wide <= width {
                self.icon(NcIcon::Pencil, (x + 4.0, y - 13.0), 16.0, dim);
                self.label((x + 24.0, y), 16.0, "start", dim, &text);
            } else {
                self.icon(NcIcon::Pencil, (x - 20.0, y - 13.0), 16.0, dim);
                self.label((x - 24.0, y), 16.0, "end", dim, &text);
            }
        }
    }

    fn chart(&mut self, model: &HistoryModel, chart: &ChartModel, y: f32, height: f32, l: Locale) {
        // A figure is wider than the mean character.
        let columns = [Side::Left, Side::Right].map(|side| {
            let axes = labels(model, chart, (1.0, 1.0)).axes;
            let texts = axes.iter().filter(|axis| axis.side == side);
            texts
                .flat_map(|axis| tick_texts(axis, l))
                .map(|text| text.chars().count() as f32 * 16.0 * 0.62 + 8.0)
                .fold(VALUE_WIDTH, f32::max)
        });
        let size = (
            CONTENT.0 - columns[0] - columns[1],
            height - UNIT_HEIGHT - TIME_HEIGHT,
        );
        let drawn = layout(model, chart, size);
        let place = (MARGIN + columns[0], y + UNIT_HEIGHT);
        self.line(format_args!(
            r#"<g class="chart" transform="translate({} {})">"#,
            place.0, place.1
        ));
        for shape in &drawn.shapes {
            self.shape(shape, size.1);
        }
        let wide = model.gap_label.chars().count() as f32 * 16.0 * CHAR_WIDTH;
        if let Some(x) = gap_label_place(&drawn.shapes, wide) {
            self.line(format_args!(
                r#"<rect x="{}" y="16" width="{}" height="24" rx="4" {}/>"#,
                x - wide / 2.0 - 4.0,
                wide + 8.0,
                paint("fill", self.p.card, 1.0)
            ));
            self.label((x, 34.0), 16.0, "middle", self.p.fg_dim, &model.gap_label);
        }
        self.labels(model, &drawn.labels, size, l);
        self.line(format_args!("</g>"));
    }

    fn legend_row(&mut self, series: &SeriesModel, (x, y): (f32, f32)) {
        let color = series_paint("stroke", series.color, 1.0, self.p);
        let dash = if series.dashed {
            r#" stroke-dasharray="6 4""#
        } else {
            ""
        };
        let middle = y + LEGEND_ROW / 2.0;
        self.line(format_args!(
            r#"<path d="M{x} {middle}h{MARK_WIDTH}" stroke-width="{}"{dash} {color}/>"#,
            series.width
        ));
        let unit = match unit_text(&series.unit) {
            "" => String::new(),
            unit => format!(" ({unit})"),
        };
        let extremes = match series.legend.extremes.as_str() {
            "" => String::new(),
            text => format!(", {text}"),
        };
        // A long name truncates and the numbers keep their width.
        let room = (LEGEND_WIDTH - MARK_WIDTH - 9.0) / (18.0 * CHAR_WIDTH);
        let rest = unit.chars().count() + extremes.chars().count();
        let free = (room as usize).saturating_sub(rest);
        let name = if series.name.chars().count() > free {
            cut(&series.name, free.saturating_sub(3).max(8))
        } else {
            series.name.clone()
        };
        let color = paint("fill", self.p.fg, 1.0);
        self.line(format_args!(
            r#"<text class="legend" x="{}" y="{}" font-size="18" {color}>{}</text>"#,
            x + MARK_WIDTH + 9.0,
            middle + 6.0,
            escape(&format!("{name}{unit}{extremes}"))
        ));
    }
}

/// The SVG document of a model that has a chart.
pub fn svg(model: &HistoryModel, title: &str, locale: Locale, p: &Palette) -> String {
    let shown: Vec<&SeriesModel> = model.series.iter().filter(|s| !s.hidden).collect();
    let legend = shown.len().div_ceil(LEGEND_COLUMNS) as f32 * LEGEND_ROW;
    let charts = model.charts.len().max(1) as f32;
    let height = (CONTENT.1 - TITLE_HEIGHT - legend - GAP * charts) / charts;

    let mut svg = Svg {
        text: String::new(),
        p,
    };
    svg.line(format_args!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="{FONTS}">"#
    ));
    svg.line(format_args!(
        r#"<defs><pattern id="gap" width="5.657" height="5.657" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><path d="M0 0v5.657" stroke-width="2" {}/></pattern></defs>"#,
        paint("stroke", p.border_strong, 0.5)
    ));
    svg.line(format_args!(
        r#"<rect width="{WIDTH}" height="{HEIGHT}" {}/>"#,
        paint("fill", p.card, 1.0)
    ));

    let range = range_text(locale, model.window);
    let baseline = MARGIN + 34.0;
    let right = MARGIN + CONTENT.0;
    let room = CONTENT.0 - range.chars().count() as f32 * 20.0 * CHAR_WIDTH - GAP;
    // The title is bold: its characters are wider.
    let title = cut(title, (room / (32.0 * (CHAR_WIDTH + 0.05))) as usize);
    let color = paint("fill", p.fg, 1.0);
    svg.line(format_args!(
        r#"<text class="title" x="{MARGIN}" y="{baseline}" font-size="32" font-weight="700" {color}>{}</text>"#,
        escape(&title)
    ));
    svg.label((right, baseline), 20.0, "end", p.fg_dim, &range);

    for (index, chart) in model.charts.iter().enumerate() {
        let y = MARGIN + TITLE_HEIGHT + index as f32 * (height + GAP);
        svg.chart(model, chart, y, height, locale);
    }
    let top = MARGIN + CONTENT.1 - legend;
    for (index, series) in shown.into_iter().enumerate() {
        let column = (index % LEGEND_COLUMNS) as f32;
        let row = (index / LEGEND_COLUMNS) as f32;
        let place = (
            MARGIN + column * (LEGEND_WIDTH + LEGEND_GAP),
            top + row * LEGEND_ROW,
        );
        svg.legend_row(series, place);
    }
    svg.line(format_args!("</svg>"));
    svg.text
}

/// "nicecooling-history-20261124T171305-20261125T171305.png".
pub fn image_name(window: (i64, i64)) -> String {
    proposed_name(window, &system_offset, "png")
}

/// Draw the document with the fonts of the system.
pub fn png(svg: &str) -> io::Result<Vec<u8>> {
    let mut options = usvg::Options::default();
    let fonts = options.fontdb_mut();
    fonts.load_system_fonts();
    drop_fonts_without_bold(fonts);
    give_a_default_font(fonts);
    let tree = usvg::Tree::from_str(svg, &options).map_err(io::Error::other)?;
    let mut image = tiny_skia::Pixmap::new(WIDTH, HEIGHT)
        .ok_or_else(|| io::Error::other("no memory for the image"))?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut image.as_mut());
    image.encode_png().map_err(io::Error::other)
}

/// Take a family of the document out when it has no bold face, as `ui_font` in `tokens.rs` does for
/// the window. A variable font has one face here: its title is not bold.
pub fn drop_fonts_without_bold(fonts: &mut Database) {
    for family in ["Adwaita Sans", "Inter"] {
        let faces: Vec<_> = fonts
            .faces()
            .filter(|face| face.families.iter().any(|(name, _)| name == family))
            .map(|face| (face.id, face.weight))
            .collect();
        if !faces.iter().any(|(_, weight)| weight.0 >= 600) {
            for (id, _) in faces {
                fonts.remove_face(id);
            }
        }
    }
}

/// The font configuration can name a sans-serif font that the system does not have.
fn give_a_default_font(fonts: &mut Database) {
    let sans = Query {
        families: &[Family::SansSerif],
        ..Query::default()
    };
    if fonts.query(&sans).is_none() {
        let first = fonts
            .faces()
            .find_map(|face| Some(face.families.first()?.0.clone()));
        if let Some(name) = first {
            fonts.set_sans_serif_family(name);
        }
    }
}

/// Write the image to a temporary file next to `path`, then give it that name. An error removes
/// the temporary file.
pub fn write(path: &Path, png: &[u8]) -> io::Result<()> {
    let (part, mut file) = create_part(path, |part| std::fs::File::create_new(part))?;
    let written = file
        .write_all(png)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&part, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}
