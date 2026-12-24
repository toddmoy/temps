use std::{env, fs, path::PathBuf, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::score::Activity;

const SEARCH: &str = "query($name: String!) {
  areas(filter: {area_name: {match: $name}}, limit: 300) {
    uuid area_name totalClimbs pathTokens
    metadata { lat lng }
    aggregate { byDiscipline { sport { total } bouldering { total } } }
  }
}";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Crag {
    /// OpenBeta area id.
    pub id: String,
    pub name: String,
    pub area: String,
    pub lat: f64,
    pub lng: f64,
    pub sport: u64,
    pub bouldering: u64,
    pub climbs: u64,
}

impl Crag {
    fn seal_rock() -> Self {
        Self {
            id: "85518ad8-c487-5547-91e5-b85e73a92952".into(),
            name: "Seal Rock".into(),
            area: "Colorado › Boulder › Flatirons › South".into(),
            lat: 39.9683,
            lng: -105.288,
            sport: 18,
            bouldering: 0,
            climbs: 27,
        }
    }

    /// Crags with no counts for either activity get the benefit of the doubt.
    pub fn offers(&self, activity: Activity) -> bool {
        let count = match activity {
            Activity::Sport => self.sport,
            Activity::Bouldering => self.bouldering,
        };
        count > 0 || self.sport + self.bouldering == 0
    }

    fn from_openbeta(area: &Value) -> Option<Self> {
        let path: Vec<&str> = area["pathTokens"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let parents = &path[..path.len().saturating_sub(1)];
        let parents = match parents {
            ["USA", rest @ ..] if !rest.is_empty() => rest,
            all => all,
        };
        let (lat, lng) = (
            area["metadata"]["lat"].as_f64()?,
            area["metadata"]["lng"].as_f64()?,
        );
        if lat == 0.0 && lng == 0.0 {
            return None;
        }
        let count = |kind: &str| {
            area["aggregate"]["byDiscipline"][kind]["total"]
                .as_u64()
                .unwrap_or(0)
        };
        Some(Self {
            id: area["uuid"].as_str()?.into(),
            name: area["area_name"].as_str()?.into(),
            area: parents.join(" › "),
            lat,
            lng,
            sport: count("sport"),
            bouldering: count("bouldering"),
            climbs: area["totalClimbs"].as_u64().unwrap_or(0),
        })
    }
}

/// Matching areas from OpenBeta, biggest first.
pub fn search(name: &str) -> Result<Vec<Crag>> {
    let reply: Value = ureq::post("https://api.openbeta.io/graphql")
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .send_json(json!({ "query": SEARCH, "variables": { "name": name } }))
        .context("could not reach OpenBeta")?
        .body_mut()
        .read_json()
        .context("unexpected reply from OpenBeta")?;
    let Some(areas) = reply["data"]["areas"].as_array() else {
        bail!("OpenBeta could not run that search");
    };
    let mut crags: Vec<Crag> = areas.iter().filter_map(Crag::from_openbeta).collect();
    crags.sort_by_key(|c| std::cmp::Reverse(c.climbs));
    Ok(crags)
}

fn path() -> Result<PathBuf> {
    let config = match env::var_os("XDG_CONFIG_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => env::home_dir()
            .context("no home directory")?
            .join(".config"),
    };
    Ok(config.join("temps").join("crags.json"))
}

pub fn load() -> Result<Vec<Crag>> {
    let path = path()?;
    if !path.exists() {
        return Ok(vec![Crag::seal_rock()]);
    }
    let text = fs::read_to_string(&path)?;
    serde_json::from_str(&text).with_context(|| format!("could not read {}", path.display()))
}

pub fn save(crags: &[&Crag]) -> Result<()> {
    let path = path()?;
    fs::create_dir_all(path.parent().context("no config directory")?)?;
    let partial = path.with_extension("json.tmp");
    fs::write(&partial, serde_json::to_string_pretty(crags)?)?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_openbeta_area() {
        let crag = Crag::from_openbeta(&json!({
            "uuid": "x", "area_name": "Boulder Canyon", "totalClimbs": 9,
            "pathTokens": ["USA", "Colorado", "Boulder", "Boulder Canyon"],
            "metadata": { "lat": 40.0, "lng": -105.4 },
            "aggregate": { "byDiscipline": { "sport": null, "bouldering": { "total": 4 } } }
        }))
        .unwrap();
        assert_eq!(crag.area, "Colorado › Boulder");
        assert!(crag.offers(Activity::Bouldering));
        assert!(!crag.offers(Activity::Sport));
    }

    #[test]
    fn skips_areas_without_coordinates() {
        let area = json!({
            "uuid": "x", "area_name": "Nowhere", "pathTokens": ["USA", "Nowhere"],
            "metadata": { "lat": null, "lng": null }
        });
        assert!(Crag::from_openbeta(&area).is_none());
    }
}
