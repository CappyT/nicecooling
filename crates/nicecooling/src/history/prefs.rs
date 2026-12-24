//! The settings of the history. The list of not recorded sensors is in `settings.toml`. The two
//! periods are in the table `meta` of `history.db`, with the data that they keep.

use std::collections::BTreeSet;

const DAY_S: u64 = 24 * 3600;
/// The bytes on disk of one Sample and of one Minute row (`docs/app.md`, "Measured size").
const SAMPLE_BYTES: u64 = 23;
const MINUTE_ROW_BYTES: u64 = 44;
/// An estimate above this has the Warning icon.
pub const ESTIMATE_WARNING_BYTES: u64 = 2_000_000_000;

/// How long the Samples stay in the store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SamplePeriod {
    Day,
    #[default]
    TwoDays,
    Week,
    Month,
}

impl SamplePeriod {
    pub const ALL: [Self; 4] = [Self::Day, Self::TwoDays, Self::Week, Self::Month];

    /// The text in the table `meta`.
    pub fn text(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::TwoDays => "48h",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|period| period.text() == text)
    }

    pub fn seconds(self) -> u64 {
        match self {
            Self::Day => DAY_S,
            Self::TwoDays => 2 * DAY_S,
            Self::Week => 7 * DAY_S,
            Self::Month => 30 * DAY_S,
        }
    }

    /// The bytes on disk of the Samples of `series` recorded Series.
    pub fn estimate(self, series: usize) -> u64 {
        series as u64 * self.seconds() * SAMPLE_BYTES
    }
}

/// How long the Minute rows stay in the store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MinutePeriod {
    Month,
    ThreeMonths,
    #[default]
    Year,
    TwoYears,
    FiveYears,
}

impl MinutePeriod {
    pub const ALL: [Self; 5] = [
        Self::Month,
        Self::ThreeMonths,
        Self::Year,
        Self::TwoYears,
        Self::FiveYears,
    ];

    /// The text in the table `meta`.
    pub fn text(self) -> &'static str {
        match self {
            Self::Month => "30d",
            Self::ThreeMonths => "90d",
            Self::Year => "1y",
            Self::TwoYears => "2y",
            Self::FiveYears => "5y",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|period| period.text() == text)
    }

    pub fn seconds(self) -> u64 {
        match self {
            Self::Month => 30 * DAY_S,
            Self::ThreeMonths => 90 * DAY_S,
            Self::Year => 365 * DAY_S,
            Self::TwoYears => 2 * 365 * DAY_S,
            Self::FiveYears => 5 * 365 * DAY_S,
        }
    }

    /// The bytes on disk of the Minute rows of `series` recorded Series.
    pub fn estimate(self, series: usize) -> u64 {
        series as u64 * (self.seconds() / 60) * MINUTE_ROW_BYTES
    }
}

/// What the history thread reads from the app settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryPrefs {
    /// The sensors and the Channels that the app does not record.
    pub excluded: BTreeSet<String>,
}
