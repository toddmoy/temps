//! A 0-5 climbing score modelled on what Climbit has said publicly: temperature
//! and humidity matter most, then wind and recent rain. The exact numbers are
//! ours, and the constants below are the place to tune them.

use chrono::{NaiveDate, TimeDelta};

use crate::weather::{Forecast, Hour};

const TEMP_WEIGHT: f64 = 0.50;
const HUMIDITY_WEIGHT: f64 = 0.35;
const WIND_WEIGHT: f64 = 0.15;

/// Degrees outside the ideal range at which the temperature score reaches zero.
const TEMP_FALLOFF_F: f64 = 20.0;
const HUMIDITY_GOOD: f64 = 40.0;
const HUMIDITY_BAD: f64 = 95.0;
const WIND_GOOD_MPH: f64 = 12.0;
const WIND_BAD_MPH: f64 = 40.0;

const DRYING_HALF_LIFE_HOURS: f64 = 12.0;
const RAIN_LOOKBACK_HOURS: i64 = 72;
/// Rain left on the rock, after drying, that takes the score to zero.
const SOAKED_IN: f64 = 0.10;

const WINDOW_HOURS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activity {
    Sport,
    Bouldering,
}

impl Activity {
    pub fn toggle(self) -> Self {
        match self {
            Self::Sport => Self::Bouldering,
            Self::Bouldering => Self::Sport,
        }
    }

    pub fn ideal_temp(self) -> (f64, f64) {
        match self {
            Self::Sport => (45.0, 65.0),
            Self::Bouldering => (35.0, 55.0),
        }
    }
}

/// Every part runs from 0 (bad) to 1 (ideal). `total` runs from 0 to 5.
#[derive(Clone, Copy, Debug)]
pub struct Score {
    pub total: f64,
    pub temp: f64,
    pub humidity: f64,
    pub wind: f64,
    pub dryness: f64,
}

pub fn label(total: f64) -> &'static str {
    match total {
        t if t >= 4.0 => "Great",
        t if t >= 3.0 => "Good",
        t if t >= 2.0 => "Fair",
        t if t >= 1.0 => "Poor",
        _ => "Stay home",
    }
}

pub fn score(hours: &[Hour], i: usize, activity: Activity) -> Score {
    let hour = &hours[i];
    let (low, high) = activity.ideal_temp();
    let outside = (low - hour.feels_like_f)
        .max(hour.feels_like_f - high)
        .max(0.0);

    let temp = (1.0 - outside / TEMP_FALLOFF_F).max(0.0);
    let humidity = falling(hour.humidity, HUMIDITY_GOOD, HUMIDITY_BAD);
    let wind = falling(hour.wind_mph, WIND_GOOD_MPH, WIND_BAD_MPH);
    let rain_risk = 1.0 - 0.7 * (1.0 - falling(hour.precip_chance, 30.0, 100.0));
    let dryness = falling(wetness(hours, i), 0.0, SOAKED_IN) * rain_risk;

    // Multiplying means one terrible factor sinks the score, where an average
    // would let dry air make up for a 100 degree day.
    let comfort = temp.powf(TEMP_WEIGHT) * humidity.powf(HUMIDITY_WEIGHT) * wind.powf(WIND_WEIGHT);

    Score {
        total: 5.0 * comfort * dryness,
        temp,
        humidity,
        wind,
        dryness,
    }
}

/// Inches of recent rain or melted snow, discounted by how long it has had to dry.
fn wetness(hours: &[Hour], i: usize) -> f64 {
    recent(hours, i)
        .map(|(age, inches)| inches * 0.5_f64.powf(age as f64 / DRYING_HALF_LIFE_HOURS))
        .sum()
}

pub fn recent_rain(hours: &[Hour], i: usize) -> f64 {
    recent(hours, i).map(|(_, inches)| inches).sum()
}

fn recent(hours: &[Hour], i: usize) -> impl Iterator<Item = (i64, f64)> {
    let now = hours[i].time;
    hours[..=i]
        .iter()
        .map(move |h| ((now - h.time).num_hours(), h.precip_in))
        .filter(|(age, _)| *age < RAIN_LOOKBACK_HOURS)
}

pub struct Window {
    pub start: usize,
    pub end: usize,
    pub score: f64,
}

/// Best daylight window on `date`, ignoring hours that have already passed.
pub fn best_on(forecast: &Forecast, date: NaiveDate, activity: Activity) -> Option<Window> {
    let now = forecast.local_now();
    let mut hours = forecast.daylight(date);
    hours.retain(|&i| forecast.hours[i].time + TimeDelta::hours(1) > now);
    best_window(&forecast.hours, &hours, activity)
}

/// Best run of hours among `candidates`, which must be consecutive indices.
fn best_window(hours: &[Hour], candidates: &[usize], activity: Activity) -> Option<Window> {
    if candidates.is_empty() {
        return None;
    }
    candidates
        .windows(WINDOW_HOURS.min(candidates.len()))
        .map(|w| Window {
            start: w[0],
            end: w[w.len() - 1],
            score: w
                .iter()
                .map(|&i| score(hours, i, activity).total)
                .sum::<f64>()
                / w.len() as f64,
        })
        .max_by(|a, b| a.score.total_cmp(&b.score))
}

/// 1 up to `good`, 0 from `bad`, and a straight line between.
fn falling(value: f64, good: f64, bad: f64) -> f64 {
    ((bad - value) / (bad - good)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(feels_like_f: f64, humidity: f64) -> Vec<Hour> {
        let start = NaiveDate::from_ymd_opt(2026, 10, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        (0..96)
            .map(|i| Hour {
                time: start + TimeDelta::hours(i),
                feels_like_f,
                humidity,
                wind_mph: 5.0,
                precip_in: 0.0,
                precip_chance: 0.0,
                is_day: true,
            })
            .collect()
    }

    #[test]
    fn ideal_conditions_score_five() {
        assert_eq!(score(&day(55.0, 30.0), 80, Activity::Sport).total, 5.0);
    }

    #[test]
    fn activity_changes_what_counts_as_ideal() {
        let cold = day(36.0, 30.0);
        let warm = day(64.0, 30.0);
        let total = |hours: &[Hour], activity| score(hours, 80, activity).total;
        assert!(total(&cold, Activity::Bouldering) > total(&cold, Activity::Sport));
        assert!(total(&warm, Activity::Sport) > total(&warm, Activity::Bouldering));
    }

    #[test]
    fn dry_air_does_not_rescue_extreme_heat() {
        assert_eq!(score(&day(100.0, 10.0), 80, Activity::Sport).total, 0.0);
    }

    #[test]
    fn humidity_lowers_the_score() {
        let dry = score(&day(55.0, 40.0), 80, Activity::Sport).total;
        let damp = score(&day(55.0, 80.0), 80, Activity::Sport).total;
        assert!(damp < dry);
    }

    #[test]
    fn rock_recovers_after_rain() {
        let mut hours = day(55.0, 30.0);
        hours[10].precip_in = 0.5;
        let at = |i| score(&hours, i, Activity::Sport).total;
        assert_eq!(at(11), 0.0);
        assert!(at(50) > 0.0 && at(50) < 5.0);
        assert!(at(75) > at(50));
        assert_eq!(at(9), 5.0);
    }

    #[test]
    fn best_window_finds_the_good_hours() {
        let mut hours = day(90.0, 30.0);
        for hour in &mut hours[8..11] {
            hour.feels_like_f = 55.0;
        }
        let window = best_window(&hours, &(6..18).collect::<Vec<_>>(), Activity::Sport).unwrap();
        assert_eq!((window.start, window.end), (8, 10));
        assert!(best_window(&hours, &[], Activity::Sport).is_none());
    }
}
