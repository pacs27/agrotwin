//! Units: the UCUM subset the catalog uses (README section 3.1).
//!
//! A unit is a scale factor (and, for `Cel`, an offset) over a vector of base dimensions. Two
//! units are compatible when their dimensions match, and then convert by scaling. Anything else is
//! a [`UnitError`] that says how to fix it, so it can surface at `graph.add` (invariant 4).
//!
//! Deviation from UCUM: `ha` is accepted as hectare. In UCUM `ha` would read as hecto-year and
//! hectare is `har`; agronomy writes `ha`, so both are accepted.

use std::fmt;

/// Base dimensions: length, mass, time, temperature, plane angle.
const DIM_NAMES: [&str; 5] = ["L", "M", "T", "Θ", "A"];
type Dim = [i8; 5];

const NONE: Dim = [0; 5];
const LENGTH: Dim = [1, 0, 0, 0, 0];
const MASS: Dim = [0, 1, 0, 0, 0];
const TIME: Dim = [0, 0, 1, 0, 0];
const TEMPERATURE: Dim = [0, 0, 0, 1, 0];
const ANGLE: Dim = [0, 0, 0, 0, 1];

/// A parsed unit: `value_in_base = value * factor + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unit {
    factor: f64,
    offset: f64,
    dim: Dim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The text is not a well-formed unit expression.
    Syntax,
    /// An atom is not in the supported subset.
    UnknownUnit,
    /// The two units measure different things.
    IncompatibleUnits,
    /// A unit with an offset (`Cel`) used inside a compound expression.
    NonLinear,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Syntax => "UnitSyntax",
            Code::UnknownUnit => "UnknownUnit",
            Code::IncompatibleUnits => "IncompatibleUnits",
            Code::NonLinear => "NonLinearUnit",
        }
    }
}

/// A unit failure. `fix` is always present: what to change to make it work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitError {
    pub code: Code,
    pub detail: String,
    pub fix: String,
}

impl fmt::Display for UnitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (fix: {})",
            self.code.as_str(),
            self.detail,
            self.fix
        )
    }
}

impl std::error::Error for UnitError {}

fn err(code: Code, detail: String, fix: &str) -> UnitError {
    UnitError {
        code,
        detail,
        fix: fix.to_string(),
    }
}

/// (symbol, factor to the base unit, dimension, accepts metric prefixes). Mass is in kg, so `g`
/// carries 1e-3.
const ATOMS: &[(&str, f64, Dim, bool)] = &[
    ("m", 1.0, LENGTH, true),
    ("g", 1e-3, MASS, true),
    ("t", 1e3, MASS, false),
    ("s", 1.0, TIME, true),
    ("min", 60.0, TIME, false),
    ("h", 3600.0, TIME, false),
    ("d", 86_400.0, TIME, false),
    ("K", 1.0, TEMPERATURE, true),
    ("rad", 1.0, ANGLE, true),
    ("deg", std::f64::consts::PI / 180.0, ANGLE, false),
    ("har", 1e4, [2, 0, 0, 0, 0], false),
    ("ha", 1e4, [2, 0, 0, 0, 0], false),
    ("L", 1e-3, [3, 0, 0, 0, 0], true),
    ("l", 1e-3, [3, 0, 0, 0, 0], true),
    ("N", 1.0, [1, 1, -2, 0, 0], true),
    ("Pa", 1.0, [-1, 1, -2, 0, 0], true),
    ("bar", 1e5, [-1, 1, -2, 0, 0], true),
    ("J", 1.0, [2, 1, -2, 0, 0], true),
    ("W", 1.0, [2, 1, -3, 0, 0], true),
    ("%", 0.01, NONE, false),
];

const PREFIXES: &[(&str, f64)] = &[
    ("G", 1e9),
    ("M", 1e6),
    ("k", 1e3),
    ("h", 1e2),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("u", 1e-6),
    ("n", 1e-9),
];

const CELSIUS_OFFSET: f64 = 273.15;

/// The atoms the engine knows (with `Cel`) and, apart, the prefixes metric atoms take.
pub(crate) fn symbols() -> (Vec<&'static str>, Vec<&'static str>) {
    let mut atoms: Vec<&str> = ATOMS.iter().map(|a| a.0).collect();
    atoms.push("Cel");
    (atoms, PREFIXES.iter().map(|p| p.0).collect())
}

fn atom(symbol: &str) -> Result<Unit, UnitError> {
    if symbol == "Cel" {
        return Ok(Unit {
            factor: 1.0,
            offset: CELSIUS_OFFSET,
            dim: TEMPERATURE,
        });
    }
    let exact = ATOMS.iter().find(|a| a.0 == symbol);
    if let Some(&(_, factor, dim, _)) = exact {
        return Ok(Unit {
            factor,
            offset: 0.0,
            dim,
        });
    }
    for &(prefix, scale) in PREFIXES {
        if let Some(rest) = symbol.strip_prefix(prefix) {
            if let Some(&(_, factor, dim, true)) = ATOMS.iter().find(|a| a.0 == rest) {
                return Ok(Unit {
                    factor: factor * scale,
                    offset: 0.0,
                    dim,
                });
            }
        }
    }
    Err(err(
        Code::UnknownUnit,
        format!("unknown unit `{symbol}`"),
        "use a UCUM unit from the catalog, e.g. mm, m3/ha, kg/ha, Cel, K, W/m2",
    ))
}

/// Splits a trailing integer exponent (`m2`, `m-1`) off a term.
fn split_exponent(term: &str) -> (&str, i32) {
    let digits = term.len() - term.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 || digits == term.len() {
        return (term, 1);
    }
    let head = &term[..term.len() - digits];
    let (head, sign) = match head.strip_suffix('-') {
        Some(h) => (h, -1),
        None => (head.strip_suffix('+').unwrap_or(head), 1),
    };
    match term[term.len() - digits..].parse::<i32>() {
        Ok(n) if !head.is_empty() => (head, sign * n),
        _ => (term, 1),
    }
}

/// UCUM's two spellings of the litre are one atom: `l`, `ml`, `hl` are read as `L`, `mL`, `hL`
/// (the catalog's), so `l/h` over `L/h` cancels.
fn litre(symbol: &str) -> String {
    match symbol.strip_suffix('l') {
        Some(prefix) if matches!(prefix, "" | "m" | "c" | "d" | "h" | "k" | "u") => {
            format!("{prefix}L")
        }
        _ => symbol.to_string(),
    }
}

/// A unit as symbolic terms (`mm` -> 1, `m3/m3` -> `m3` cancels), so formulas can multiply and
/// divide units and still print a readable result. Atoms are kept as written; `m` and `km` do
/// not cancel each other (convert first).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Terms(std::collections::BTreeMap<String, i32>);

impl Terms {
    pub fn parse(text: &str) -> Result<Terms, UnitError> {
        Unit::parse(text)?; // reports syntax and unknown atoms with a fix
        let mut terms = Terms::default();
        let (mut depth, mut start, mut divides) = (0, 0, false);
        let mut push = |divides: bool, term: &str| {
            if term == "1" || (term.starts_with('{') && term.ends_with('}')) {
                return;
            }
            let (symbol, exp) = split_exponent(term);
            terms.add(&litre(symbol), if divides { -exp } else { exp });
        };
        for (i, c) in text.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                '.' | '/' if depth == 0 => {
                    if i > start {
                        push(divides, &text[start..i]);
                    }
                    divides = c == '/';
                    start = i + 1;
                }
                _ => {}
            }
        }
        push(divides, &text[start..]);
        Ok(terms)
    }

    fn add(&mut self, symbol: &str, exp: i32) {
        let e = self.0.entry(symbol.to_string()).or_insert(0);
        *e += exp;
        if *e == 0 {
            self.0.remove(symbol);
        }
    }

    pub fn is_one(&self) -> bool {
        self.0.is_empty()
    }

    pub fn mul(&self, other: &Terms) -> Terms {
        let mut out = self.clone();
        for (s, e) in &other.0 {
            out.add(s, *e);
        }
        out
    }

    pub fn div(&self, other: &Terms) -> Terms {
        let mut out = self.clone();
        for (s, e) in &other.0 {
            out.add(s, -*e);
        }
        out
    }

    pub fn powi(&self, n: i32) -> Terms {
        Terms(
            self.0
                .iter()
                .filter(|(_, e)| **e * n != 0)
                .map(|(s, e)| (s.clone(), e * n))
                .collect(),
        )
    }

    /// Square root, if every exponent is even.
    pub fn sqrt(&self) -> Option<Terms> {
        self.0
            .values()
            .all(|e| e % 2 == 0)
            .then(|| Terms(self.0.iter().map(|(s, e)| (s.clone(), e / 2)).collect()))
    }

    /// UCUM text: numerators joined by `.`, then each denominator term after a `/`.
    pub fn render(&self) -> String {
        let atom = |s: &str, e: i32| {
            if e == 1 {
                s.to_string()
            } else {
                format!("{s}{e}")
            }
        };
        let top: Vec<String> = self
            .0
            .iter()
            .filter(|(_, e)| **e > 0)
            .map(|(s, e)| atom(s, *e))
            .collect();
        let bottom: Vec<String> = self
            .0
            .iter()
            .filter(|(_, e)| **e < 0)
            .map(|(s, e)| atom(s, -*e))
            .collect();
        let head = if top.is_empty() {
            "1".to_string()
        } else {
            top.join(".")
        };
        bottom.iter().fold(head, |acc, b| format!("{acc}/{b}"))
    }
}

impl Unit {
    /// The dimensionless unit `1`.
    pub const ONE: Unit = Unit {
        factor: 1.0,
        offset: 0.0,
        dim: NONE,
    };

    /// Parses a UCUM expression: terms joined by `.` (multiply) and `/` (divide), each an atom
    /// with an optional prefix and integer exponent, `1`, or a `{annotation}` (which counts as 1).
    pub fn parse(text: &str) -> Result<Unit, UnitError> {
        let syntax = |why: &str| {
            err(
                Code::Syntax,
                format!("`{text}` is not a unit expression: {why}"),
                "write terms joined by `.` or `/`, e.g. `kg/ha`, `m3/m3`, `W/m2`",
            )
        };
        if text.trim().is_empty() {
            return Err(syntax("it is empty"));
        }
        let mut terms: Vec<(bool, &str)> = Vec::new(); // (divides, term text)
        let (mut depth, mut start, mut divides) = (0, 0, false);
        for (i, c) in text.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                '.' | '/' if depth == 0 => {
                    if i > start || !terms.is_empty() {
                        terms.push((divides, &text[start..i]));
                    } else if c == '.' {
                        return Err(syntax("a leading `.`"));
                    }
                    divides = c == '/';
                    start = i + 1;
                }
                _ => {}
            }
        }
        if depth != 0 {
            return Err(syntax("unbalanced braces"));
        }
        terms.push((divides, &text[start..]));

        let compound = terms.len() > 1;
        let mut unit = Unit::ONE;
        for (divides, term) in terms {
            if term.is_empty() {
                return Err(syntax("an empty term"));
            }
            let (symbol, exp) = if term.starts_with('{') && term.ends_with('}') {
                ("1", 1)
            } else {
                split_exponent(term)
            };
            let u = if symbol == "1" {
                Unit::ONE
            } else {
                atom(symbol)?
            };
            if u.offset != 0.0 && (compound || exp != 1) {
                return Err(err(
                    Code::NonLinear,
                    format!("`{text}` combines `{symbol}`, which has an offset, with other terms"),
                    "convert to K first (`K` has no offset), then combine",
                ));
            }
            let exp = if divides { -exp } else { exp };
            let power = i8::try_from(exp).map_err(|_| syntax("an exponent out of range"))?;
            unit.factor *= u.factor.powi(exp);
            unit.offset = u.offset;
            for (d, ud) in unit.dim.iter_mut().zip(u.dim) {
                *d += ud * power;
            }
        }
        Ok(unit)
    }

    /// True when `self` and `other` measure the same thing, so values convert between them.
    pub fn compatible(&self, other: &Unit) -> bool {
        self.dim == other.dim
    }

    pub fn is_dimensionless(&self) -> bool {
        self.dim == NONE
    }

    /// True for a unit whose zero is not the quantity's zero (`Cel`, `[degF]`), where a
    /// difference of two values is not a value in the same unit.
    pub fn has_offset(&self) -> bool {
        self.offset != 0.0
    }

    /// Human-readable dimension, e.g. `L` for mm and `L-1 M1 T-2` for Pa. `1` if dimensionless.
    pub fn dimension(&self) -> String {
        let parts: Vec<String> = DIM_NAMES
            .iter()
            .zip(self.dim)
            .filter(|(_, n)| *n != 0)
            .map(|(name, n)| {
                if n == 1 {
                    (*name).to_string()
                } else {
                    format!("{name}{n}")
                }
            })
            .collect();
        if parts.is_empty() {
            "1".to_string()
        } else {
            parts.join(" ")
        }
    }

    /// Converts `value` from `self` to `to`.
    pub fn convert(&self, value: f64, to: &Unit) -> Result<f64, UnitError> {
        if !self.compatible(to) {
            return Err(err(
                Code::IncompatibleUnits,
                format!(
                    "cannot convert [{}] to [{}]",
                    self.dimension(),
                    to.dimension()
                ),
                "pick a target unit that measures the same quantity, or add an op that \
                 changes it (e.g. multiply by a rate)",
            ));
        }
        let base = value * self.factor + self.offset;
        Ok((base - to.offset) / to.factor)
    }
}

/// The units a client offers to pick from, in its canonical spelling, with a few plain words:
/// what an editor lists instead of a free text box. Any other UCUM expression the engine parses
/// is still accepted; these are the ones a farm uses.
const CHOICES: &[(&str, &str)] = &[
    ("1", "no units (an index, a ratio)"),
    ("%", "percent"),
    ("{count}", "a count"),
    ("mm", "millimetres (rain, irrigation)"),
    ("cm", "centimetres"),
    ("m", "metres"),
    ("km", "kilometres"),
    ("m2", "square metres"),
    ("ha", "hectares"),
    ("km2", "square kilometres"),
    ("mL", "millilitres"),
    ("L", "litres"),
    ("hL", "hectolitres"),
    ("m3", "cubic metres"),
    ("g", "grams"),
    ("kg", "kilograms"),
    ("t", "tonnes"),
    ("L/ha", "litres per hectare"),
    ("m3/ha", "cubic metres per hectare"),
    ("L/m2", "litres per square metre"),
    ("mL/ha", "millilitres per hectare"),
    ("g/ha", "grams per hectare"),
    ("kg/ha", "kilograms per hectare"),
    ("t/ha", "tonnes per hectare"),
    ("{seed}/ha", "seeds per hectare"),
    ("{plant}/ha", "plants per hectare"),
    ("{tree}/ha", "trees per hectare"),
    ("{seed}/m2", "seeds per square metre"),
    ("{plant}/m2", "plants per square metre"),
    ("mm/h", "millimetres per hour"),
    ("mm/d", "millimetres per day"),
    ("L/h", "litres per hour"),
    ("L/s", "litres per second"),
    ("m3/h", "cubic metres per hour"),
    ("m/s", "metres per second"),
    ("km/h", "kilometres per hour"),
    ("mm/m", "millimetres per metre of soil"),
    ("m3/m3", "volume per volume (soil moisture)"),
    ("Cel", "degrees Celsius"),
    ("K", "kelvin"),
    ("deg", "degrees (angle)"),
    ("W/m2", "watts per square metre"),
    ("MJ/m2", "megajoules per square metre"),
    ("kPa", "kilopascals"),
    ("bar", "bar"),
    ("s", "seconds"),
    ("min", "minutes"),
    ("h", "hours"),
    ("d", "days"),
];

/// One of [`CHOICES`]: its code, plain words and dimension (as [`Unit::dimension`] writes it).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Choice {
    pub code: &'static str,
    pub title: &'static str,
    pub dimension: String,
}

/// Every unit a client offers to pick from.
pub fn choices() -> Vec<Choice> {
    CHOICES
        .iter()
        .filter_map(|(code, title)| {
            let unit = Unit::parse(code).ok()?;
            Some(Choice {
                code,
                title,
                dimension: unit.dimension(),
            })
        })
        .collect()
}

/// The units a layer in `units` converts to (what `core/convert@1` may take as `to`).
pub fn choices_like(units: &str) -> Result<Vec<Choice>, UnitError> {
    let dimension = Unit::parse(units)?.dimension();
    Ok(choices()
        .into_iter()
        .filter(|c| c.dimension == dimension)
        .collect())
}

/// Converts `value` between two unit expressions.
pub fn convert(value: f64, from: &str, to: &str) -> Result<f64, UnitError> {
    Unit::parse(from)?.convert(value, &Unit::parse(to)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1.0)
    }

    #[test]
    fn every_catalog_unit_parses() {
        for var in Catalog::builtin().iter() {
            Unit::parse(&var.units)
                .unwrap_or_else(|e| panic!("{} has units `{}`: {e}", var.alias, var.units));
        }
    }

    #[test]
    fn catalog_units_have_the_expected_dimension() {
        let table = [
            ("m", "L"),
            ("mm", "L"),
            ("mm/d", "L T-1"),
            ("cm/d", "L T-1"),
            ("m/s", "L T-1"),
            ("mm/m", "1"),
            ("m2/m2", "1"),
            ("m3/m3", "1"),
            ("W/m2", "M T-3"),
            ("t/ha", "L-2 M"),
            ("K", "Θ"),
            ("deg", "A"),
            ("%", "1"),
            ("1", "1"),
            ("{count}", "1"),
        ];
        for (text, dim) in table {
            assert_eq!(Unit::parse(text).unwrap().dimension(), dim, "{text}");
        }
    }

    #[test]
    fn the_catalog_covers_every_unit_in_the_table() {
        // Guards the test above: a new catalog unit must be added to it on purpose.
        let known = [
            "m", "mm", "mm/d", "cm/d", "m/s", "mm/m", "m2/m2", "m3/m3", "W/m2", "t/ha", "K", "deg",
            "%", "1", "{count}",
        ];
        for var in Catalog::builtin().iter() {
            assert!(
                known.contains(&var.units.as_str()),
                "{}: `{}`",
                var.alias,
                var.units
            );
        }
    }

    #[test]
    fn valid_conversions() {
        let table = [
            (1.0, "mm", "m3/ha", 10.0),
            (10.0, "m3/ha", "mm", 1.0),
            (1.0, "t/ha", "kg/ha", 1000.0),
            (2500.0, "kg/ha", "t/ha", 2.5),
            (0.0, "Cel", "K", 273.15),
            (300.0, "K", "Cel", 26.85),
            (100.0, "Cel", "K", 373.15),
            (1.0, "m", "mm", 1000.0),
            (86.4, "mm/d", "m/s", 86.4e-3 / 86_400.0),
            (50.0, "%", "1", 0.5),
            (5.0, "mm/m", "%", 0.5),
            (180.0, "deg", "rad", std::f64::consts::PI),
            (1.0, "W/m2", "mW/m2", 1000.0),
            (3.0, "{count}", "1", 3.0),
            (1.0, "ha", "har", 1.0),
            (1.0, "ha", "m2", 1e4),
            (1.0, "hPa", "Pa", 100.0),
            (1.0, "L/m2", "mm", 1.0),
        ];
        for (value, from, to, want) in table {
            let got = convert(value, from, to).unwrap_or_else(|e| panic!("{from}->{to}: {e}"));
            assert!(
                close(got, want),
                "{value} {from} -> {to}: got {got}, want {want}"
            );
        }
    }

    #[test]
    fn every_choice_parses_and_converts_within_its_dimension() {
        assert_eq!(choices().len(), CHOICES.len(), "a choice does not parse");
        let volume: Vec<&str> = choices_like("L.m2/ha")
            .unwrap()
            .iter()
            .map(|c| c.code)
            .collect();
        assert_eq!(volume, ["mL", "L", "hL", "m3"]);
        assert!(choices_like("mm")
            .unwrap()
            .iter()
            .any(|c| c.code == "m3/ha"));
        assert!(choices_like("kg/").is_err());
    }

    #[test]
    fn round_trips_are_stable() {
        for (a, b) in [
            ("mm", "m3/ha"),
            ("kg/ha", "t/ha"),
            ("K", "Cel"),
            ("mm/d", "m/s"),
        ] {
            let there = convert(12.5, a, b).unwrap();
            assert!(close(convert(there, b, a).unwrap(), 12.5), "{a} <-> {b}");
        }
    }

    #[test]
    fn rejected_conversions_carry_a_fix() {
        let table = [
            ("mm", "K", Code::IncompatibleUnits),
            ("mm", "mm/d", Code::IncompatibleUnits),
            ("kg/ha", "mm", Code::IncompatibleUnits),
            ("W/m2", "K", Code::IncompatibleUnits),
            ("deg", "1", Code::IncompatibleUnits),
            ("mm", "furlong", Code::UnknownUnit),
            ("mm", "", Code::Syntax),
            ("m/", "m", Code::Syntax),
            ("m..s", "m", Code::Syntax),
            ("{count", "1", Code::Syntax),
            ("Cel/s", "K", Code::NonLinear),
            ("Cel2", "K", Code::NonLinear),
        ];
        for (from, to, code) in table {
            let e = convert(1.0, from, to).expect_err(&format!("{from} -> {to}"));
            assert_eq!(e.code, code, "{from} -> {to}: {e}");
            assert!(!e.fix.is_empty(), "{from} -> {to} has no fix");
        }
    }

    #[test]
    fn incompatibility_names_both_dimensions() {
        let e = convert(1.0, "mm", "K").unwrap_err();
        assert!(
            e.detail.contains("[L]") && e.detail.contains("[Θ]"),
            "{}",
            e.detail
        );
        assert_eq!(e.code.as_str(), "IncompatibleUnits");
    }

    #[test]
    fn parsing_handles_exponents_prefixes_and_leading_slash() {
        assert!(Unit::parse("m-1")
            .unwrap()
            .compatible(&Unit::parse("/m").unwrap()));
        assert!(Unit::parse("kg.m/s2")
            .unwrap()
            .compatible(&Unit::parse("N").unwrap()));
        assert!(Unit::parse("min")
            .unwrap()
            .compatible(&Unit::parse("s").unwrap()));
        assert!(close(convert(1.0, "min", "s").unwrap(), 60.0));
        assert!(close(convert(1.0, "h", "min").unwrap(), 60.0));
        assert!(Unit::parse("m2/m2").unwrap().is_dimensionless());
    }

    #[test]
    fn display_includes_code_and_fix() {
        let e = Unit::parse("furlong").unwrap_err();
        let text = e.to_string();
        assert!(
            text.starts_with("UnknownUnit:") && text.contains("fix:"),
            "{text}"
        );
    }

    #[test]
    fn both_spellings_of_the_litre_are_one_term() {
        let per = Terms::parse("l/h")
            .unwrap()
            .div(&Terms::parse("L/h").unwrap());
        assert!(per.is_one(), "{}", per.render());
        assert_eq!(Terms::parse("ml/ha").unwrap().render(), "mL/ha");
        assert_eq!(Terms::parse("kg/l").unwrap().render(), "kg/L");
        assert_eq!(Terms::parse("Cel").unwrap().render(), "Cel");
    }
}
