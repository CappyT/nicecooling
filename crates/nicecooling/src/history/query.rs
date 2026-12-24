//! Read the history for the chart: the 1 s samples of a window of 48 hours or less while the store
//! holds them, else the 1 minute aggregates. A gap is a time with no row, or a row with no value.

use super::db::HistoryDb;

/// A chart of a longer window draws minute rows: this limits it to 172 800 points per sensor.
const SAMPLE_WINDOW_S: i64 = 48 * 3600;
/// Two samples that are further apart than this have a gap between them.
pub const SAMPLE_GAP_S: i64 = 10;
/// Two minute rows that are further apart than this have a gap between them.
pub const MINUTE_GAP_S: i64 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// The 1 s samples.
    Samples,
    /// The 1 minute aggregates: the line is the mean, the band is min to max.
    Minutes,
}

impl Resolution {
    pub fn gap_s(self) -> i64 {
        match self {
            Self::Samples => SAMPLE_GAP_S,
            Self::Minutes => MINUTE_GAP_S,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartPoint {
    pub t: i64,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
}

/// One sensor in one window. A segment is a run of points without a gap.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesData {
    pub sensor: String,
    pub unit: String,
    pub resolution: Resolution,
    pub segments: Vec<Vec<ChartPoint>>,
}

impl SeriesData {
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn points(&self) -> impl Iterator<Item = &ChartPoint> {
        self.segments.iter().flatten()
    }
}

/// Samples while the store holds the ones of `from..=to` for every sensor, else minute rows. The
/// samples of a sensor are gone when a minute row of the range ends before the first sample.
pub fn data_kind(
    db: &HistoryDb,
    sensors: &[String],
    from: i64,
    to: i64,
) -> rusqlite::Result<Resolution> {
    for sensor in sensors {
        let Some(minute) = db.first_minute(sensor, from, to)? else {
            continue;
        };
        let sample = db.first_sample(sensor, from, to)?;
        if sample.is_none_or(|sample| minute + 60 <= sample) {
            return Ok(Resolution::Minutes);
        }
    }
    Ok(Resolution::Samples)
}

/// The rows that a chart draws for all its sensors.
pub fn window_kind(
    db: &HistoryDb,
    sensors: &[String],
    from: i64,
    to: i64,
) -> rusqlite::Result<Resolution> {
    if to - from > SAMPLE_WINDOW_S {
        return Ok(Resolution::Minutes);
    }
    data_kind(db, sensors, from, to)
}

/// Load one sensor for `from..=to` (Unix seconds). `kind` comes from `window_kind`.
pub fn load_series(
    db: &HistoryDb,
    sensor: &str,
    from: i64,
    to: i64,
    kind: Resolution,
) -> rusqlite::Result<SeriesData> {
    let unit = db.series_unit(sensor)?.unwrap_or_default();
    let rows: Vec<(i64, Option<ChartPoint>)> = match kind {
        Resolution::Samples => db
            .samples(sensor, from, to)?
            .into_iter()
            .map(|(t, value)| {
                (
                    t,
                    value.map(|value| ChartPoint {
                        t,
                        mean: value,
                        min: value,
                        max: value,
                    }),
                )
            })
            .collect(),
        Resolution::Minutes => db
            .minutes(sensor, from, to)?
            .into_iter()
            .map(|row| {
                let point = row
                    .mean
                    .zip(row.min)
                    .zip(row.max)
                    .map(|((mean, min), max)| ChartPoint {
                        t: row.t + 30,
                        mean,
                        min,
                        max,
                    });
                (row.t, point)
            })
            .collect(),
    };

    let gap = kind.gap_s();
    let mut segments: Vec<Vec<ChartPoint>> = Vec::new();
    let mut last_t: Option<i64> = None;
    let mut current: Vec<ChartPoint> = Vec::new();
    for (t, point) in rows {
        let broken = last_t.is_some_and(|last| t - last > gap);
        if (broken || point.is_none()) && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
        }
        last_t = Some(t);
        if let Some(point) = point {
            current.push(point);
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    Ok(SeriesData {
        sensor: sensor.to_owned(),
        unit,
        resolution: kind,
        segments,
    })
}

/// Reduce a segment to `max_points` or fewer: each bucket keeps its mean, its minimum and its
/// maximum. A chart is not wider than a few thousand pixels, so this keeps it fast.
pub fn downsample(segment: &[ChartPoint], max_points: usize) -> Vec<ChartPoint> {
    if max_points < 2 || segment.len() <= max_points {
        return segment.to_vec();
    }
    let size = segment.len().div_ceil(max_points);
    segment
        .chunks(size)
        .map(|chunk| {
            let n = chunk.len() as f64;
            ChartPoint {
                t: chunk[chunk.len() / 2].t,
                mean: chunk.iter().map(|p| p.mean).sum::<f64>() / n,
                min: chunk.iter().map(|p| p.min).fold(f64::INFINITY, f64::min),
                max: chunk
                    .iter()
                    .map(|p| p.max)
                    .fold(f64::NEG_INFINITY, f64::max),
            }
        })
        .collect()
}

/// Reduce a series to one point per time bucket, as unbroken runs. A bucket starts at a
/// multiple of its width in Unix time, so it keeps its point while the window moves.
///
/// Two consecutive buckets are in one run when they touch, or when one segment of the series has
/// points in both. So a gap that is not wider than a bucket makes no break.
pub fn time_buckets(series: &SeriesData, width_s: i64) -> Vec<Vec<ChartPoint>> {
    // The bucket number, the sum and the count of its means, and its point.
    let mut current: Option<(i64, f64, usize, ChartPoint)> = None;
    let mut runs: Vec<Vec<ChartPoint>> = Vec::new();
    // The current bucket starts a new run.
    let mut starts_run = true;
    let close =
        |runs: &mut Vec<Vec<ChartPoint>>, bucket: (i64, f64, usize, ChartPoint), new: bool| {
            let (_, sum, count, mut point) = bucket;
            point.mean = sum / count as f64;
            match runs.last_mut() {
                Some(run) if !new => run.push(point),
                _ => runs.push(vec![point]),
            }
        };
    for segment in &series.segments {
        for (index, point) in segment.iter().enumerate() {
            let bucket = point.t.div_euclid(width_s);
            match &mut current {
                Some((number, sum, count, merged)) if *number == bucket => {
                    *sum += point.mean;
                    *count += 1;
                    merged.min = merged.min.min(point.min);
                    merged.max = merged.max.max(point.max);
                }
                _ => {
                    if let Some(done) = current.take() {
                        // The point before this one is in the last bucket, so the segment has
                        // points in both unless it starts here.
                        let joined = index > 0 || bucket - done.0 <= 1;
                        close(&mut runs, done, starts_run);
                        starts_run = !joined;
                    }
                    let start = ChartPoint {
                        t: bucket * width_s,
                        ..*point
                    };
                    current = Some((bucket, point.mean, 1, start));
                }
            }
        }
    }
    if let Some(done) = current {
        close(&mut runs, done, starts_run);
    }
    runs
}
