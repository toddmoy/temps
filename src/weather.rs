use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Utc};
use serde::Deserialize;

use crate::crag::Crag;

const FIELDS: &str = "apparent_temperature,relative_humidity_2m,wind_speed_10m,precipitation,precipitation_probability,is_day";

#[derive(Clone, Debug)]
pub struct Hour {
    pub time: NaiveDateTime,
    /// Accounts for sun and wind as well as air temperature.
    pub feels_like_f: f64,
    pub humidity: f64,
    pub wind_mph: f64,
    pub precip_in: f64,
    pub precip_chance: f64,
    pub is_day: bool,
}

pub struct Forecast {
    pub hours: Vec<Hour>,
    pub utc_offset: TimeDelta,
}

impl Forecast {
    /// Current time at the crag, not on this computer.
    pub fn local_now(&self) -> NaiveDateTime {
        Utc::now().naive_utc() + self.utc_offset
    }

    pub fn index_at(&self, time: NaiveDateTime) -> usize {
        self.hours
            .partition_point(|h| h.time <= time)
            .saturating_sub(1)
    }

    pub fn daylight(&self, date: NaiveDate) -> Vec<usize> {
        (0..self.hours.len())
            .filter(|&i| self.hours[i].is_day && self.hours[i].time.date() == date)
            .collect()
    }
}

/// Open-Meteo replies with a bare object for one place and a list for several.
#[derive(Deserialize)]
#[serde(untagged)]
enum Reply {
    One(Box<Response>),
    Many(Vec<Response>),
}

#[derive(Deserialize)]
struct Response {
    utc_offset_seconds: i64,
    hourly: Hourly,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    apparent_temperature: Vec<Option<f64>>,
    relative_humidity_2m: Vec<Option<f64>>,
    wind_speed_10m: Vec<Option<f64>>,
    precipitation: Vec<Option<f64>>,
    precipitation_probability: Vec<Option<f64>>,
    is_day: Vec<Option<f64>>,
}

/// Forecasts for every crag in one request, in the same order.
pub fn fetch(crags: &[Crag]) -> Result<Vec<Forecast>> {
    let join = |value: fn(&Crag) -> f64| {
        let values: Vec<String> = crags.iter().map(|c| value(c).to_string()).collect();
        values.join(",")
    };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&hourly={FIELDS}\
         &past_days=3&forecast_days=7&timezone=auto\
         &temperature_unit=fahrenheit&wind_speed_unit=mph&precipitation_unit=inch",
        join(|c| c.lat),
        join(|c| c.lng)
    );
    let reply: Reply = ureq::get(&url)
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .call()
        .context("could not reach Open-Meteo")?
        .body_mut()
        .read_json()
        .context("unexpected reply from Open-Meteo")?;
    let responses = match reply {
        Reply::One(response) => vec![*response],
        Reply::Many(responses) => responses,
    };
    ensure!(
        responses.len() == crags.len(),
        "Open-Meteo returned the wrong number of forecasts"
    );
    responses.into_iter().map(parse).collect()
}

fn parse(response: Response) -> Result<Forecast> {
    let h = response.hourly;
    let at = |values: &[Option<f64>], i: usize| values.get(i).copied().flatten();
    let mut hours = Vec::with_capacity(h.time.len());
    for (i, time) in h.time.iter().enumerate() {
        let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%dT%H:%M")?;
        let (Some(feels_like_f), Some(humidity), Some(wind_mph)) = (
            at(&h.apparent_temperature, i),
            at(&h.relative_humidity_2m, i),
            at(&h.wind_speed_10m, i),
        ) else {
            continue;
        };
        hours.push(Hour {
            time,
            feels_like_f,
            humidity,
            wind_mph,
            precip_in: at(&h.precipitation, i).unwrap_or(0.0),
            precip_chance: at(&h.precipitation_probability, i).unwrap_or(0.0),
            is_day: at(&h.is_day, i).unwrap_or(0.0) > 0.5,
        });
    }
    ensure!(!hours.is_empty(), "Open-Meteo returned no usable hours");
    Ok(Forecast {
        hours,
        utc_offset: TimeDelta::seconds(response.utc_offset_seconds),
    })
}
