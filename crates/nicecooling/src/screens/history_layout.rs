//! The geometry of one chart of the History screen: the model and a plot size give shapes. The
//! screen and the image draw the same shapes. A point is in px from the upper left corner of the
//! plot.

use crate::history::query::{ChartPoint, Resolution};
use crate::history::views::SeriesColor;
use crate::i18n::Locale;
use crate::model::Severity;
use crate::screens::history::{Axis, ChartModel, HistoryModel, SeriesModel, Side};

pub type Point = (f32, f32);

/// The opacity of the band of the Minute rows, and of the fill under a line.
const BAND_OPACITY: f32 = 0.2;
const FILL_OPACITY: f32 = 0.1;
/// The dash and the gap of the Series from the seventh position on.
const SERIES_DASH: (f32, f32) = (6.0, 4.0);
const NOTE_DASH: (f32, f32) = (4.0, 4.0);

/// The least px of a gap at each side of its label.
const GAP_LABEL_MARGIN: f32 = 6.0;

/// What a shape shows. The output gives it the color of its theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Grid,
    Axis,
    Alarm,
    Warning,
    Note,
    Series(SeriesColor),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line {
        points: Vec<Point>,
        width: f32,
        ink: Ink,
        dash: Option<(f32, f32)>,
    },
    Area {
        points: Vec<Point>,
        ink: Ink,
        opacity: f32,
    },
    /// The hatched ground of a gap, over the height of the plot.
    Gap { x: f32, width: f32 },
}

/// The labels of one y axis.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisLabels {
    pub side: Side,
    pub unit: String,
    /// The decimals that the ticks need.
    pub digits: usize,
    /// The y and the value of each tick, from the top.
    pub ticks: Vec<(f32, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Labels {
    pub axes: Vec<AxisLabels>,
    /// The x and the Unix time of each tick.
    pub times: Vec<(f32, i64)>,
    /// The x of each marker of the model.
    pub markers: Vec<f32>,
    /// The x of each Note of the model. Its icon is at the lower end of the plot.
    pub notes: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartLayout {
    /// In the order of the drawing.
    pub shapes: Vec<Shape>,
    pub labels: Labels,
}

/// The scales of a plot.
struct Scale {
    from: i64,
    span: f64,
    width: f32,
    height: f32,
}

impl Scale {
    fn new(window: (i64, i64), (width, height): (f32, f32)) -> Self {
        Self {
            from: window.0,
            span: (window.1 - window.0).max(1) as f64,
            width,
            height,
        }
    }

    fn x(&self, t: i64) -> f32 {
        let x = (t - self.from) as f64 / self.span * f64::from(self.width);
        (x as f32).clamp(0.0, self.width)
    }

    fn y(&self, axis: &Axis, value: f64) -> f32 {
        // A value far outside fixed limits keeps a finite place.
        let fraction = ((value - axis.min) / (axis.max - axis.min)).clamp(-1e4, 1e4);
        self.height - fraction as f32 * self.height
    }

    /// The points of one value of a segment.
    fn trace(
        &self,
        axis: &Axis,
        segment: &[ChartPoint],
        value: fn(&ChartPoint) -> f64,
    ) -> Vec<Point> {
        segment
            .iter()
            .map(|point| (self.x(point.t), self.y(axis, value(point))))
            .collect()
    }
}

/// `points` with a new point at each crossing of the upper and the lower edge of the plot. Each
/// step between two points is then inside the plot or outside it.
fn with_crossings(points: &[Point], height: f32) -> Vec<Point> {
    let mut all: Vec<Point> = Vec::with_capacity(points.len());
    for &(x, y) in points {
        if let Some(&(x0, y0)) = all.last() {
            let mut edges = [0.0, height];
            if y < y0 {
                edges.reverse();
            }
            for edge in edges {
                if (y0 < edge && edge < y) || (y < edge && edge < y0) {
                    all.push((x0 + (x - x0) * (edge - y0) / (y - y0), edge));
                }
            }
        }
        all.push((x, y));
    }
    all
}

/// The parts of a line that are inside the plot.
fn cut_line(points: &[Point], height: f32) -> Vec<Vec<Point>> {
    let inside = |y: f32| (0.0..=height).contains(&y);
    let mut parts: Vec<Vec<Point>> = Vec::new();
    let mut part: Vec<Point> = Vec::new();
    for point in with_crossings(points, height) {
        if inside(point.1) {
            part.push(point);
        } else if !part.is_empty() {
            parts.push(std::mem::take(&mut part));
        }
    }
    parts.push(part);
    parts.retain(|part| part.len() > 1);
    parts
}

/// The area between two lines, cut at the edges of the plot.
fn area_between(upper: &[Point], lower: &[Point], height: f32) -> Vec<Point> {
    let cut = |points: &[Point]| -> Vec<Point> {
        with_crossings(points, height)
            .into_iter()
            .map(|(x, y)| (x, y.clamp(0.0, height)))
            .collect()
    };
    let mut outline = cut(upper);
    outline.extend(cut(lower).into_iter().rev());
    outline
}

fn series_shapes(series: &SeriesModel, axis: &Axis, scale: &Scale, shapes: &mut Vec<Shape>) {
    let ink = Ink::Series(series.color);
    for segment in &series.segments {
        if segment.len() < 2 {
            continue;
        }
        let mean = scale.trace(axis, segment, |point| point.mean);
        if series.fill {
            let edge: Vec<Point> = mean.iter().map(|(x, _)| (*x, scale.height)).collect();
            shapes.push(Shape::Area {
                points: area_between(&mean, &edge, scale.height),
                ink,
                opacity: FILL_OPACITY,
            });
        }
        if series.resolution == Resolution::Minutes {
            let high = scale.trace(axis, segment, |point| point.max);
            let low = scale.trace(axis, segment, |point| point.min);
            shapes.push(Shape::Area {
                points: area_between(&high, &low, scale.height),
                ink,
                opacity: BAND_OPACITY,
            });
        }
        for points in cut_line(&mean, scale.height) {
            shapes.push(Shape::Line {
                points,
                width: f32::from(series.width),
                ink,
                dash: series.dashed.then_some(SERIES_DASH),
            });
        }
    }
}

/// The decimals of the ticks: as many as the four steps from `min` to `max` need, and at most the
/// ones that show 1% of a step.
fn tick_digits(min: f64, max: f64) -> usize {
    let step = (max - min) / 4.0;
    let most = (2.0 - step.log10().floor()).clamp(0.0, 6.0) as usize;
    (0..most)
        .find(|digits| {
            let scale = 10_f64.powi(*digits as i32);
            [min, step].iter().all(|value| {
                let scaled = value * scale;
                (scaled - scaled.round()).abs() < 1e-6 * step * scale
            })
        })
        .unwrap_or(most)
}

/// The labels of the ticks of an axis.
pub fn tick_texts(axis: &AxisLabels, locale: Locale) -> Vec<String> {
    axis.ticks
        .iter()
        .map(|(_, value)| locale.decimal(*value, axis.digits))
        .collect()
}

/// The middle of the widest gap, for a label of `width` px. `None` when no gap has room for it.
pub fn gap_label_place(shapes: &[Shape], width: f32) -> Option<f32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Gap { x, width } => Some((*x, *width)),
            _ => None,
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, room)| *room >= width + 2.0 * GAP_LABEL_MARGIN)
        .map(|(x, room)| x + room / 2.0)
}

/// The places of the labels of a chart. A width of 1 gives each x as a fraction.
pub fn labels(model: &HistoryModel, chart: &ChartModel, size: (f32, f32)) -> Labels {
    let scale = Scale::new(model.window, size);
    let (from, to) = model.window;
    Labels {
        axes: chart
            .axes
            .iter()
            .map(|axis| AxisLabels {
                side: axis.side,
                unit: axis.unit_text.clone(),
                digits: tick_digits(axis.min, axis.max),
                ticks: (0..=4)
                    .map(|step| {
                        let fraction = f64::from(step) / 4.0;
                        (
                            size.1 * fraction as f32,
                            axis.max - (axis.max - axis.min) * fraction,
                        )
                    })
                    .collect(),
            })
            .collect(),
        times: (0..=4)
            .map(|step| (size.0 * step as f32 / 4.0, from + (to - from) * step / 4))
            .collect(),
        markers: model.markers.iter().map(|m| scale.x(m.t)).collect(),
        notes: model.notes.iter().map(|n| scale.x(n.t)).collect(),
    }
}

/// The shapes and the labels of one chart of the model.
pub fn layout(model: &HistoryModel, chart: &ChartModel, size: (f32, f32)) -> ChartLayout {
    let scale = Scale::new(model.window, size);
    let (width, height) = size;
    let line = |points: [Point; 2], width: f32, ink: Ink| Shape::Line {
        points: points.to_vec(),
        width,
        ink,
        dash: None,
    };
    let mut shapes: Vec<Shape> = (0..4)
        .map(|step| {
            let y = height * step as f32 / 4.0;
            line([(0.0, y), (width, y)], 1.0, Ink::Grid)
        })
        .collect();
    shapes.push(line([(0.0, height), (width, height)], 1.0, Ink::Axis));
    shapes.extend(model.gaps.iter().map(|(start, end)| {
        let x = scale.x(*start);
        Shape::Gap {
            x,
            width: (scale.x(*end) - x).max(1.0),
        }
    }));
    shapes.extend(model.markers.iter().map(|marker| {
        let x = scale.x(marker.t);
        let ink = match marker.severity {
            Severity::Alarm => Ink::Alarm,
            Severity::Warning => Ink::Warning,
        };
        line([(x, 0.0), (x, height)], 1.5, ink)
    }));
    shapes.extend(model.notes.iter().map(|note| {
        let x = scale.x(note.t);
        Shape::Line {
            points: vec![(x, 0.0), (x, height)],
            width: 1.0,
            ink: Ink::Note,
            dash: Some(NOTE_DASH),
        }
    }));
    for series in chart.series.iter().filter_map(|i| model.series.get(*i)) {
        if !series.hidden
            && let Some(axis) = chart.axes.iter().find(|axis| axis.unit == series.unit)
        {
            series_shapes(series, axis, &scale, &mut shapes);
        }
    }
    ChartLayout {
        shapes,
        labels: labels(model, chart, size),
    }
}
