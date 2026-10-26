//! The variable catalog: an index over standards (README section 3.1).
//!
//! `catalog/variables.yaml` is embedded at build time, so the engine behaves the same from every
//! binding. `catalog/context.jsonld` is generated from the same file by `catalog/build.py`; the
//! tests below keep the two in agreement.

use std::collections::BTreeMap;

use serde::Deserialize;

const SOURCE: &str = include_str!("../../catalog/variables.yaml");

/// Prefix of ids that are ours because no standard has one.
pub const AGROTWIN_PREFIX: &str = "agrotwin:";

/// How an id relates to the standard term it points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Match {
    Exact,
    Close,
    Broad,
    Narrow,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CellMethods {
    pub area: Option<String>,
    pub time: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Upsample {
    pub space: Option<String>,
    pub time: Option<String>,
}

/// One catalog entry. `alias` is the key it is declared under.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Variable {
    #[serde(skip)]
    pub alias: String,
    pub id: String,
    #[serde(rename = "match")]
    pub match_: Option<Match>,
    pub units: String,
    pub values: Option<[f64; 2]>,
    /// What each whole value of a map of classes means, in words (`"8": clay loam`).
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub cell_methods: CellMethods,
    pub upsample: Upsample,
    #[serde(default)]
    pub dims: Vec<String>,
}

impl Variable {
    /// True for ids we define ourselves (`agrotwin:*`) rather than a standard's.
    pub fn is_agrotwin(&self) -> bool {
        self.id.starts_with(AGROTWIN_PREFIX)
    }
}

#[derive(Deserialize)]
struct File {
    version: String,
    cf_version: u32,
    variables: BTreeMap<String, Variable>,
}

/// The loaded catalog.
#[derive(Debug, Clone)]
pub struct Catalog {
    pub version: String,
    pub cf_version: u32,
    variables: BTreeMap<String, Variable>,
}

impl Catalog {
    /// The catalog shipped with this build.
    ///
    /// # Panics
    /// If the embedded file is malformed; `just check` guarantees it is not.
    pub fn builtin() -> Self {
        // Read once: every `graph.add` starts from it.
        static BUILTIN: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
        BUILTIN
            .get_or_init(|| {
                Self::parse(SOURCE).expect("embedded catalog/variables.yaml must be valid")
            })
            .clone()
    }

    pub fn parse(yaml: &str) -> Result<Self, serde_yaml_ng::Error> {
        let file: File = serde_yaml_ng::from_str(yaml)?;
        let mut variables = file.variables;
        for (alias, variable) in &mut variables {
            variable.alias.clone_from(alias);
        }
        Ok(Self {
            version: file.version,
            cf_version: file.cf_version,
            variables,
        })
    }

    pub fn get(&self, alias: &str) -> Option<&Variable> {
        self.variables.get(alias)
    }

    /// All variables that point at a canonical id (`tmax` and `air_temperature` share one).
    pub fn by_id(&self, id: &str) -> Vec<&Variable> {
        self.variables.values().filter(|v| v.id == id).collect()
    }

    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.variables.keys().map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Variable> {
        self.variables.values()
    }

    pub fn len(&self) -> usize {
        self.variables.len()
    }

    pub fn is_empty(&self) -> bool {
        self.variables.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTEXT: &str = include_str!("../../catalog/context.jsonld");

    #[test]
    fn builtin_loads_all_case_11_1_variables() {
        let c = Catalog::builtin();
        assert_eq!(c.len(), 71);
        assert_eq!(c.cf_version, 95);
        assert!(!c.is_empty());
    }

    #[test]
    fn lookup_by_alias() {
        let c = Catalog::builtin();
        let ndvi = c.get("ndvi").unwrap();
        assert_eq!(ndvi.alias, "ndvi");
        assert_eq!(ndvi.id, "cf:normalized_difference_vegetation_index");
        assert_eq!(ndvi.units, "1");
        assert_eq!(ndvi.values, Some([-1.0, 1.0]));
        assert_eq!(ndvi.match_, Some(Match::Exact));
        assert_eq!(ndvi.cell_methods.time.as_deref(), Some("point"));
        assert_eq!(ndvi.upsample.space.as_deref(), Some("bilinear"));
        assert!(c.get("no_such_variable").is_none());
    }

    #[test]
    fn maps_of_classes_have_labels() {
        let c = Catalog::builtin();
        let texture = c.get("soil_texture").unwrap();
        assert_eq!(texture.labels.len(), 12);
        assert_eq!(texture.labels["8"], "clay loam");
        assert!(c.get("ndvi").unwrap().labels.is_empty());
    }

    #[test]
    fn agrotwin_ids_have_no_match() {
        let c = Catalog::builtin();
        let ours: Vec<_> = c.iter().filter(|v| v.is_agrotwin()).collect();
        assert_eq!(ours.len(), 34);
        assert!(ours.iter().all(|v| v.match_.is_none()));
        assert!(c
            .iter()
            .filter(|v| !v.is_agrotwin())
            .all(|v| v.match_.is_some()));
    }

    #[test]
    fn aliases_sharing_an_id_are_all_found() {
        let c = Catalog::builtin();
        let mut got: Vec<_> = c
            .by_id("cf:air_temperature")
            .iter()
            .map(|v| v.alias.as_str())
            .collect();
        got.sort_unstable();
        assert_eq!(got, ["air_temperature", "tmax", "tmin"]);
        assert!(c.by_id("cf:nothing").is_empty());
    }

    #[test]
    fn dims_are_read() {
        let c = Catalog::builtin();
        assert!(c.iter().any(|v| v.dims == ["depth"]));
    }

    /// The alias -> id table must equal the generated JSON-LD, so Rust and `build.py` cannot drift.
    #[test]
    fn alias_table_equals_generated_context() {
        let ctx: serde_json::Value = serde_json::from_str(CONTEXT).unwrap();
        let ctx = ctx["@context"].as_object().unwrap();
        let expected: BTreeMap<&str, &str> = ctx
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "cf" | "agrotwin"))
            .map(|(k, v)| (k.as_str(), v.as_str().unwrap()))
            .collect();
        let c = Catalog::builtin();
        let got: BTreeMap<&str, &str> = c
            .iter()
            .map(|v| (v.alias.as_str(), v.id.as_str()))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn malformed_catalog_is_an_error() {
        assert!(Catalog::parse("version: 1\n").is_err());
        assert!(Catalog::parse("variables: [").is_err());
    }
}
