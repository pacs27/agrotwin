//! Models shared through HuggingFace (docs/SHARING.md section 2): what an `hf://` reference
//! means, and the `README.md` a published model repo carries. Downloading and uploading are the
//! bindings' job (they hold the user's token); what a reference says and which tags a card earns
//! are decided here, once.
//!
//! [`ModelRef::parse`] reads many spellings and keeps one (invariant 5):
//!
//! | written | canonical |
//! |---|---|
//! | `hf://owner/repo`, `HF://owner/repo/` | `hf://owner/repo` |
//! | `hf://owner/repo@3F9A2C1` | `hf://owner/repo@3f9a2c1` |
//! | `https://huggingface.co/owner/repo`, `huggingface.co/owner/repo` | `hf://owner/repo` |
//! | `https://huggingface.co/owner/repo/tree/v1`, `.../commit/<sha>` | `hf://owner/repo@v1` |
//!
//! A bare `owner/repo` is refused (it could be a local path), as are a missing owner, a path
//! inside the repo and names HuggingFace would not take.

use crate::graph::{Code, Error};
use crate::model::ModelCard;

/// A model repo on HuggingFace, at a revision (a commit, branch or tag) or at its default branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRef {
    pub repo: String,
    pub revision: Option<String>,
}

fn err(text: &str, detail: String, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: String::new(),
        detail: format!("`{text}` {detail}"),
        fix: vec![fix.into()],
    }
}

/// HuggingFace's rule for owner and repo names: letters, digits, `-`, `_` and `.`, starting with
/// a letter or digit, at most 96 characters, no `--` or `..`.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.len() <= 96
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("--")
        && !name.contains("..")
}

/// A commit id: 7 to 40 hex digits.
fn is_commit(rev: &str) -> bool {
    (7..=40).contains(&rev.len()) && rev.chars().all(|c| c.is_ascii_hexdigit())
}

impl ModelRef {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let t = text.trim();
        let lower = t.to_ascii_lowercase();
        let example = "hf://owner/repo or hf://owner/repo@<commit>";
        let (path, from_url) = if lower.starts_with("hf://") {
            (&t[5..], false)
        } else if let Some(i) = ["https://", "http://", ""]
            .iter()
            .map(|s| format!("{s}huggingface.co/"))
            .find(|p| lower.starts_with(p.as_str()))
            .map(|p| p.len())
        {
            (&t[i..], true)
        } else {
            let fix = if t.split('/').count() == 2 && !t.contains("://") {
                format!(
                    "write `hf://{t}` for a HuggingFace repo, or pass `weights=` for a local card"
                )
            } else {
                format!("write {example}")
            };
            return Err(err(
                text,
                "is not a HuggingFace model reference".into(),
                fix,
            ));
        };
        let path = path.trim_end_matches('/');
        let (path, at) = match path.split_once('@') {
            Some((p, rev)) if from_url => {
                return Err(err(
                    text,
                    format!("has `@{rev}` in a web address"),
                    format!("write `hf://{p}@{rev}` or `https://huggingface.co/{p}/tree/{rev}`"),
                ))
            }
            Some((p, rev)) => (p, Some(rev)),
            None => (path, None),
        };
        let parts: Vec<&str> = path.split('/').collect();
        let (owner, repo, rest) = match parts.as_slice() {
            [owner, repo] => (*owner, *repo, None),
            [owner, repo, kind, rev] if from_url && matches!(*kind, "tree" | "commit") => {
                (*owner, *repo, Some(*rev))
            }
            [_] | [] => {
                return Err(err(
                    text,
                    "names no owner".into(),
                    format!("write {example}: models live under a user or organization"),
                ))
            }
            _ => {
                return Err(err(
                    text,
                    "points inside a repo".into(),
                    format!("name the repo only ({example}); the model is its `twin-model.yaml` and `model.onnx`"),
                ))
            }
        };
        for name in [owner, repo] {
            if !valid_name(name) {
                return Err(err(
                    text,
                    format!("has `{name}`, which HuggingFace does not take as a name"),
                    "use letters, digits, `-`, `_` and `.` (start with a letter or digit; no `--` or `..`)",
                ));
            }
        }
        let revision = match at.or(rest).map(str::trim) {
            None => None,
            Some("") => {
                return Err(err(
                    text,
                    "has an empty revision after `@`".into(),
                    format!(
                    "write a commit, branch or tag after `@`, or drop it: `hf://{owner}/{repo}`"
                ),
                ))
            }
            Some(rev) if rev.chars().any(|c| c.is_whitespace() || c == '@') => {
                return Err(err(
                    text,
                    format!("has `{rev}` as revision"),
                    "write a commit id, branch or tag (no spaces or `@`)",
                ))
            }
            // Commit ids are case-insensitive; branch and tag names are not.
            Some(rev) if is_commit(rev) => Some(rev.to_ascii_lowercase()),
            Some(rev) => Some(rev.to_string()),
        };
        Ok(Self {
            repo: format!("{owner}/{repo}"),
            revision,
        })
    }

    /// Whether the revision is a full commit id, so the reference always means the same files.
    pub fn pinned(&self) -> bool {
        self.revision
            .as_deref()
            .is_some_and(|r| r.len() == 40 && is_commit(r))
    }

    /// The one spelling: `hf://owner/repo` or `hf://owner/repo@revision`.
    pub fn canonical(&self) -> String {
        match &self.revision {
            Some(rev) => format!("hf://{}@{rev}", self.repo),
            None => format!("hf://{}", self.repo),
        }
    }
}

/// Tags a published model gets (SHARING section 2.1): `agrotwin`, `agrotwin-model`, its tasks,
/// the crops (EPPO) and regions (ISO 3166) it is valid for, and its resolution (`res-10m`).
pub fn tags(card: &ModelCard) -> Vec<String> {
    let props = &card.stac()["properties"];
    let valid = |key: &str| -> Vec<String> {
        props["agrotwin:valid_for"][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let mut tags = vec!["agrotwin".to_string(), "agrotwin-model".to_string()];
    tags.extend(card.tasks.iter().cloned());
    tags.extend(valid("crop"));
    tags.extend(valid("region"));
    tags.extend(card.res.iter().map(|r| format!("res-{r}")));
    let mut seen = std::collections::HashSet::new();
    tags.retain(|t| seen.insert(t.clone()));
    tags
}

fn variables(tensors: &[crate::model::Tensor]) -> String {
    tensors
        .iter()
        .map(|t| {
            let what = if t.variables.is_empty() {
                t.bands.join(", ")
            } else {
                t.variables.join(", ")
            };
            format!("- `{}`: {what}", t.name)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `README.md` of a published model: HuggingFace front matter (`library_name: agrotwin`,
/// the license in lowercase SPDX as the Hub writes it, [`tags`]) and a short body saying what
/// goes in and out.
pub fn readme(card: &ModelCard) -> String {
    let props = &card.stac()["properties"];
    let mut front = String::from("---\nlibrary_name: agrotwin\n");
    if let Some(license) = props["license"].as_str() {
        front.push_str(&format!("license: {}\n", license.to_ascii_lowercase()));
    }
    front.push_str("tags:\n");
    for tag in tags(card) {
        front.push_str(&format!("- {tag}\n"));
    }
    front.push_str("---\n");
    let description = match props["description"].as_str() {
        Some(d) => format!("{d}\n\n"),
        None => String::new(),
    };
    let res = match &card.res {
        Some(r) => format!(" Trained at {r}."),
        None => String::new(),
    };
    format!(
        "{front}\n# {name}\n\n{description}An agrotwin model ({tasks}).{res} The card is \
         `twin-model.yaml` (STAC MLM, also as `model.stac.json`); the weights are `model.onnx`.\n\n\
         ## Inputs\n\n{inputs}\n\n## Outputs\n\n{outputs}\n\n## Use\n\n```python\n\
         from agrotwin import Twin\n\ntw = Twin()\nmodel = tw.model(\"hf://<this repo>@<commit>\")\n\
         ```\n",
        name = card.name,
        tasks = card.tasks.join(", "),
        inputs = variables(&card.inputs),
        outputs = variables(&card.outputs),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    #[test]
    fn a_reference_has_one_spelling() {
        for (text, want) in [
            ("hf://paco/om-grove", "hf://paco/om-grove"),
            (" HF://paco/om-grove/ ", "hf://paco/om-grove"),
            ("hf://paco/om-grove@3F9A2C1", "hf://paco/om-grove@3f9a2c1"),
            ("hf://paco/om-grove@Main", "hf://paco/om-grove@Main"),
            ("https://huggingface.co/paco/om-grove", "hf://paco/om-grove"),
            (
                "huggingface.co/paco/om-grove/tree/v1",
                "hf://paco/om-grove@v1",
            ),
        ] {
            assert_eq!(ModelRef::parse(text).unwrap().canonical(), want, "{text}");
        }
        let sha = "a".repeat(40);
        assert!(ModelRef::parse(&format!("hf://p/m@{sha}"))
            .unwrap()
            .pinned());
        assert!(!ModelRef::parse("hf://p/m@aaaaaaa").unwrap().pinned());
    }

    #[test]
    fn a_reference_that_could_mean_something_else_is_refused() {
        for text in [
            "paco/om-grove",
            "hf://om-grove",
            "hf://paco/om-grove/model.onnx",
            "hf://paco/om--grove",
            "hf://paco/om-grove@",
            "https://huggingface.co/paco/om-grove@v1",
            "s3://bucket/model",
        ] {
            let e = ModelRef::parse(text).expect_err(text);
            assert_eq!(e.code, Code::InvalidParam, "{text}");
            assert!(!e.fix.is_empty() && !e.fix[0].is_empty(), "{text}");
        }
        let e = ModelRef::parse("paco/om-grove").unwrap_err();
        assert!(e.fix[0].contains("hf://paco/om-grove"), "{e:?}");
    }

    #[test]
    fn the_readme_tags_say_what_the_model_is_for() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/models/");
        let yaml =
            std::fs::read_to_string(format!("{root}plant-detector.twin-model.yaml")).unwrap();
        let card = ModelCard::parse(&yaml, &Catalog::builtin()).unwrap();
        assert_eq!(
            tags(&card),
            [
                "agrotwin",
                "agrotwin-model",
                "object-detection",
                "OLVEU",
                "res-0.03m"
            ]
        );
        let text = readme(&card);
        assert!(
            text.starts_with("---\nlibrary_name: agrotwin\nlicense: cc0-1.0\ntags:\n- agrotwin\n")
        );
        assert!(text.contains("# plant-detector") && text.contains("- `image`: red, green, blue"));
    }
}
