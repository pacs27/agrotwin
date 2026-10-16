//! The products a crop can be declared as in SIGPAC (`cod_producto`, the code list SIGPAC
//! publishes at `codigossigpac/cod_producto.json`, kept in `data/`), and the words for them.
//!
//! A product is written canonically as SIGPAC's own name for it in lower case, without accents
//! and with `_` between words: `olivo`, `maiz`, `trigo_duro`, `vina`. Also read: its code
//! (`101`, `"101"`) and its name as SIGPAC writes it (`OLIVO`, `Maíz`, `trigo duro`). No two
//! products have the same word.

use std::sync::OnceLock;

use serde_json::Value;

/// One product: its code, its word and SIGPAC's name for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    pub code: i64,
    pub word: String,
    pub name: String,
}

/// Every product, in the order of their codes.
pub fn all() -> &'static [Product] {
    static ALL: OnceLock<Vec<Product>> = OnceLock::new();
    ALL.get_or_init(|| {
        let rows: Vec<(i64, String)> =
            serde_json::from_str(include_str!("../data/cod_producto.json"))
                .expect("the product list reads");
        rows.into_iter()
            .map(|(code, name)| Product {
                code,
                word: word_of(&name),
                name,
            })
            .collect()
    })
}

/// `Trigo   Duro` → `trigo_duro`, `MAÍZ` → `maiz`, `VIÑA` → `vina`.
pub fn word_of(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut gap = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// The product a value names, by any accepted form.
pub fn read(value: &Value) -> Option<&'static Product> {
    let code = match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => return None,
    };
    if let Some(code) = code {
        return all().iter().find(|p| p.code == code);
    }
    let word = word_of(value.as_str()?);
    all().iter().find(|p| p.word == word)
}

/// The product of a canonical word.
pub fn by_word(word: &str) -> Option<&'static Product> {
    all().iter().find(|p| p.word == word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_product_has_a_word_of_its_own() {
        let mut words: Vec<&str> = all().iter().map(|p| p.word.as_str()).collect();
        assert!(words.len() > 900);
        words.sort_unstable();
        let n = words.len();
        words.dedup();
        assert_eq!(words.len(), n);
        assert!(words.iter().all(|w| !w.is_empty()));
    }

    #[test]
    fn products_are_read_by_code_or_name() {
        for (from, to) in [
            (json!(101), "olivo"),
            (json!(" 101 "), "olivo"),
            (json!("OLIVO"), "olivo"),
            (json!("Maíz"), "maiz"),
            (json!("trigo  duro"), "trigo_duro"),
            (json!("VIÑA"), "vina"),
        ] {
            assert_eq!(read(&from).map(|p| p.word.as_str()), Some(to), "{from}");
        }
        for bad in [json!("olive"), json!(99999), json!(true)] {
            assert!(read(&bad).is_none(), "{bad}");
        }
        assert_eq!(by_word("maiz").unwrap().code, 4);
    }
}
