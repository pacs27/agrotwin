//! A SIGPAC reference: province, municipality, aggregate, zone, polygon, parcel and, when it
//! names one, the enclosure (recinto). Written canonically as its numbers joined by `:`, the way
//! the SIGPAC viewer shows them: `14:900:0:0:5:12:1`, or `14:900:0:0:5:12` for every enclosure
//! of the parcel.
//!
//! Accepted forms: the numbers separated by `:`, `-`, `/`, `.`, `,`, `_` or spaces (leading
//! zeros dropped: `014` is `14`), or a list of them. Six or seven numbers; fewer are refused,
//! since four or five could leave out the aggregate and zone or the enclosure and the engine never
//! guesses which.

use serde_json::Value;

/// The example the fixes give.
pub const EXAMPLE: &str = "14:900:0:0:5:12:1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    pub province: u32,
    pub municipality: u32,
    pub aggregate: u32,
    pub zone: u32,
    pub polygon: u32,
    pub parcel: u32,
    /// `None`: every enclosure of the parcel.
    pub enclosure: Option<u32>,
}

impl Reference {
    /// Reads any accepted form; the error says what was wrong.
    pub fn read(value: &Value) -> Result<Self, String> {
        let parts: Vec<String> = match value {
            Value::String(text) => text
                .split(|c: char| {
                    matches!(c, ':' | '-' | '/' | '.' | ',' | '_') || c.is_whitespace()
                })
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect(),
            Value::Array(items) => items
                .iter()
                .map(|v| match v {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.trim().to_string(),
                    other => other.to_string(),
                })
                .collect(),
            other => return Err(format!("`{other}` is not a SIGPAC reference")),
        };
        let numbers = parts
            .iter()
            .map(|p| {
                p.parse::<u32>()
                    .ok()
                    .filter(|_| p.chars().all(|c| c.is_ascii_digit()))
                    .ok_or_else(|| format!("`{p}` in the reference is not a whole number"))
            })
            .collect::<Result<Vec<u32>, String>>()?;
        let [province, municipality, aggregate, zone, polygon, parcel] =
            numbers[..numbers.len().min(6)]
        else {
            return Err(format!(
                "the reference has {} numbers, and a SIGPAC reference has 7 (6 for a whole parcel)",
                numbers.len()
            ));
        };
        let enclosure = match numbers.len() {
            6 => None,
            7 => Some(numbers[6]),
            n => {
                return Err(format!(
                    "the reference has {n} numbers, and a SIGPAC reference has 7 (6 for a whole parcel)"
                ))
            }
        };
        if !(1..=52).contains(&province) {
            return Err(format!(
                "`{province}` is not a Spanish province: their codes go from 1 to 52"
            ));
        }
        Ok(Self {
            province,
            municipality,
            aggregate,
            zone,
            polygon,
            parcel,
            enclosure,
        })
    }

    /// The canonical form: `14:900:0:0:5:12:1`.
    pub fn word(&self) -> String {
        let mut parts = vec![
            self.province,
            self.municipality,
            self.aggregate,
            self.zone,
            self.polygon,
            self.parcel,
        ];
        parts.extend(self.enclosure);
        parts
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(":")
    }

    /// The address of its enclosures in SIGPAC's query service at `base`: `recinfo` for one,
    /// `recinfoparc` for every enclosure of the parcel.
    pub fn url(&self, base: &str) -> String {
        let path = self.word().replace(':', "/");
        match self.enclosure {
            Some(_) => format!("{base}/recinfo/{path}.geojson"),
            None => format!("{base}/recinfoparc/{path}.geojson"),
        }
    }
}

/// What to write instead of a reference that does not read.
pub fn fix() -> String {
    format!(
        "write `reference` as the seven numbers of the SIGPAC viewer: province, municipality, aggregate, zone, polygon, parcel and enclosure, e.g. `{EXAMPLE}` (the first six for every enclosure of the parcel)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn references_are_read_in_any_separator_and_written_with_colons() {
        for (from, to) in [
            (json!("14:900:0:0:5:12:1"), "14:900:0:0:5:12:1"),
            (json!(" 14-900-0-0-5-12-1 "), "14:900:0:0:5:12:1"),
            (json!("014/900/000/00/005/0012/1"), "14:900:0:0:5:12:1"),
            (json!("14 900 0 0 5 12"), "14:900:0:0:5:12"),
            (json!([14, 900, 0, 0, 5, 12, 1]), "14:900:0:0:5:12:1"),
            (json!(["14", "900", "0", "0", "5", "12"]), "14:900:0:0:5:12"),
        ] {
            assert_eq!(Reference::read(&from).unwrap().word(), to, "{from}");
        }
    }

    #[test]
    fn short_long_or_wrong_references_are_refused() {
        for bad in [
            json!("14:900:5:12"),
            json!("14:900:0:5:12"),
            json!("14:900:0:0:5:12:1:3"),
            json!("14:900:0:0:5:12:a"),
            json!("14:900:0:0:-5:12:1x"),
            json!("60:900:0:0:5:12:1"),
            json!(14),
        ] {
            assert!(Reference::read(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_enclosure_or_the_whole_parcel_is_asked_for() {
        let one = Reference::read(&json!("14:900:0:0:5:12:1")).unwrap();
        assert_eq!(
            one.url("https://q"),
            "https://q/recinfo/14/900/0/0/5/12/1.geojson"
        );
        let all = Reference::read(&json!("14:900:0:0:5:12")).unwrap();
        assert_eq!(
            all.url("https://q"),
            "https://q/recinfoparc/14/900/0/0/5/12.geojson"
        );
    }
}
