//! The plugin's ops, each a shape read from SIGPAC when the node is added (a shape travels in its
//! spec, [`agrotwin_engine::shape`]):
//!
//! - `sigpac/recinto@1`: the enclosure a reference names, or every enclosure of a parcel, from
//!   SIGPAC's query service (`recinfo`, `recinfoparc`).
//! - `sigpac/recintos@1`: every enclosure that overlaps an area, from SIGPAC's OGC API
//!   (`collections/recintos`).
//! - `sigpac/declared_crops@1`: the enclosures declared for the CAP this campaign over an area,
//!   of one product or any, irrigated, rainfed or either (`collections/cultivo_declarado`). Each
//!   line of a declaration is the part of the enclosure it covers, so an enclosure sown with
//!   wheat and sunflower is two parts. The product may also be the one declared on most of
//!   another shape (`like`): the same crop as this field, around it.
//!
//! And one map, computed when the twin runs:
//!
//! - `sigpac/declared_products@1`: SIGPAC's code of the product declared at each pixel of an
//!   area (`1` soft wheat, `33` sunflower, `101` olive…), nodata where nothing is declared.
//! - `sigpac/declared_irrigation@1`: whether what is declared at each pixel is irrigated (1) or
//!   rainfed (0), nodata where nothing is declared.
//!
//! Whole enclosures are given, not cut to the area: `core/intersection@1` cuts them. Answers are
//! kept a week (in memory and in `~/.cache/agrotwin/sigpac`), so a twin opened again, or edited,
//! asks SIGPAC once; when SIGPAC does not answer, an older answer kept is used.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::Value;
use sha2::{Digest, Sha256};

use agrotwin_engine::connectors::{Fetch, Memo};
use agrotwin_engine::field::{Boundary, Polygon};
use agrotwin_engine::graph::{Code, Error, Kind, Spec};
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Window};
use agrotwin_engine::shape::{boundary_of, Geometry};

use crate::crops;
use crate::reference::{self, Reference};

pub const RECINTO: &str = "sigpac/recinto@1";
pub const RECINTOS: &str = "sigpac/recintos@1";
pub const DECLARED: &str = "sigpac/declared_crops@1";
pub const PRODUCTS: &str = "sigpac/declared_products@1";
pub const IRRIGATION: &str = "sigpac/declared_irrigation@1";

/// The pixel size of `sigpac/declared_products@1` when `resolution` is not given.
pub const RESOLUTION: &str = "10m";
/// The most pixels of a map of products.
const MOST_PIXELS: usize = 25_000_000;

/// SIGPAC's query service (an enclosure or a parcel by its reference).
pub const QUERY: &str = "https://sigpac-hubcloud.es/servicioconsultassigpac/query";
/// SIGPAC's OGC API - Features (the layers over an area).
pub const OGC: &str = "https://sigpac-hubcloud.es/ogcapi";

/// Features asked for per page of the OGC API; it answers fewer (250), so pages are read until
/// one comes empty or every feature it matched is read.
const PAGE: usize = 1000;
/// The most features read over one area (a 20 km radius of farmland holds some 50,000
/// declarations).
pub const MOST: usize = 150_000;
/// Pages of the OGC API asked for at once.
const AT_ONCE: usize = 6;
/// How long an answer is kept before SIGPAC is asked again.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

/// Where SIGPAC is read from and how: the addresses, the HTTP client and the folder answers are
/// kept in (none: only in memory).
pub struct Service {
    pub query: String,
    pub ogc: String,
    fetch: Arc<dyn Fetch>,
    store: Option<PathBuf>,
    memo: Memo<Value>,
}

impl Service {
    pub fn new(
        query: impl Into<String>,
        ogc: impl Into<String>,
        fetch: Arc<dyn Fetch>,
        store: Option<PathBuf>,
    ) -> Self {
        Self {
            query: query.into(),
            ogc: ogc.into(),
            fetch,
            store,
            memo: Memo::new(Duration::from_secs(3600)),
        }
    }

    /// SIGPAC itself over HTTP, answers kept in `~/.cache/agrotwin/sigpac`.
    pub fn live() -> Self {
        let store = std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".cache")
                .join("agrotwin")
                .join("sigpac")
        });
        Self::new(
            QUERY,
            OGC,
            Arc::new(agrotwin_engine::connectors::Http),
            store,
        )
    }

    /// The JSON at `url`: kept in memory, then on disk while it is fresh, then asked for; an
    /// answer kept on disk, however old, when SIGPAC does not answer.
    pub fn json(&self, url: &str) -> Result<Arc<Value>, PluginError> {
        self.memo.get_or(url, || {
            let file = self.store.as_ref().map(|dir| {
                let key = Sha256::digest(url.as_bytes());
                let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
                dir.join(format!("{hex}.json"))
            });
            let kept = |fresh: bool| -> Option<Value> {
                let file = file.as_ref()?;
                if fresh {
                    let age = std::fs::metadata(file)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| SystemTime::now().duration_since(t).ok())?;
                    if age > KEEP {
                        return None;
                    }
                }
                serde_json::from_slice(&std::fs::read(file).ok()?).ok()
            };
            if let Some(value) = kept(true) {
                return Ok(value);
            }
            let asked = self.fetch.get(url).and_then(|bytes| {
                serde_json::from_slice::<Value>(&bytes)
                    .map(|v| (v, bytes))
                    .map_err(|e| {
                        PluginError::new(
                            format!("SIGPAC did not answer {url} with JSON: {e}"),
                            "SIGPAC may be down: try again later",
                        )
                    })
            });
            match asked {
                Ok((value, bytes)) => {
                    if let Some(file) = &file {
                        // Keeping it is only a saving: a folder that cannot be written is let be.
                        let _ = std::fs::create_dir_all(file.parent().expect("a folder"))
                            .and_then(|()| std::fs::write(file, &bytes));
                    }
                    Ok(value)
                }
                Err(e) => kept(false).ok_or(e),
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Recinto,
    Recintos,
    Declared,
    Products,
    Irrigation,
}

pub struct SigpacOp {
    manifest: Manifest,
    what: What,
    service: Arc<Service>,
}

/// The ops, reading from `service`.
pub fn ops(service: Arc<Service>) -> Vec<SigpacOp> {
    let op = |name: &str, what, inputs, params: &[&str]| SigpacOp {
        manifest: Manifest {
            op: name.to_string(),
            inputs,
            params: params.iter().map(|p| p.to_string()).collect(),
            requires: Vec::new(),
        },
        what,
        service: service.clone(),
    };
    vec![
        op(RECINTO, What::Recinto, (0, 0), &["reference"]),
        op(RECINTOS, What::Recintos, (1, 1), &[]),
        op(DECLARED, What::Declared, (1, 2), &["crop", "system"]),
        // Its area is a shape, given as `boundary` once the twin runs (`shape::lower`).
        op(
            PRODUCTS,
            What::Products,
            (0, 1),
            &["system", "resolution", "boundary"],
        ),
        op(
            IRRIGATION,
            What::Irrigation,
            (0, 1),
            &["resolution", "boundary"],
        ),
    ]
}

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// A request that failed, as an error of the node at `at`.
fn unanswered(at: &str, e: PluginError) -> Error {
    error(Code::InvalidParam, at, e.detail, e.fix)
}

/// How a declared crop is watered (`parc_sistexp`): `R` irrigated, `S` rainfed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Any,
    Irrigated,
    Rainfed,
}

impl System {
    pub const WORDS: &'static [&'static str] = &["any", "irrigated", "rainfed"];

    /// `irrigated`, `R`, `regadío`; `rainfed`, `S`, `secano`, `dry`; `any`, `both`, `all`.
    pub fn read(word: &str) -> Option<Self> {
        match crops::word_of(word).as_str() {
            "any" | "both" | "all" | "either" => Some(Self::Any),
            "irrigated" | "irrigation" | "r" | "regadio" => Some(Self::Irrigated),
            "rainfed" | "dry" | "dryland" | "s" | "secano" => Some(Self::Rainfed),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Irrigated => "irrigated",
            Self::Rainfed => "rainfed",
        }
    }

    fn admits(self, feature: &Value) -> bool {
        let code = feature["properties"]["parc_sistexp"].as_str();
        match self {
            Self::Any => true,
            Self::Irrigated => code == Some("R"),
            Self::Rainfed => code == Some("S"),
        }
    }
}

/// What tells one feature from another: its key in SIGPAC (`dn_pk`), else its geometry. Each
/// line of a declaration is a feature of its own, with the part of the enclosure it covers, so an
/// enclosure sown with wheat and sunflower is two features.
fn key(feature: &Value) -> String {
    match &feature["properties"]["dn_pk"] {
        Value::Number(n) => n.to_string(),
        _ => feature["geometry"].to_string(),
    }
}

/// The polygons of a feature, to the centimetre (seven decimals of a degree).
fn polygons(feature: &Value) -> Option<Vec<Polygon>> {
    let (b, _) = Boundary::read(&feature["geometry"]).ok()?;
    let round = |v: f64| (v * 1e7).round() / 1e7;
    Some(
        b.polygons
            .into_iter()
            .map(|p| {
                p.into_iter()
                    .map(|r| r.into_iter().map(|[x, y]| [round(x), round(y)]).collect())
                    .collect()
            })
            .collect(),
    )
}

fn bounds_of(rings: &[Vec<[f64; 2]>]) -> [f64; 4] {
    rings.iter().flatten().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, [x, y]| [b[0].min(*x), b[1].min(*y), b[2].max(*x), b[3].max(*y)],
    )
}

/// Whether segments `a`-`b` and `c`-`d` cross or touch.
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0
}

/// Whether `polygon` and `area` share some ground (or a border).
pub fn overlaps(polygon: &Polygon, area: &Boundary) -> bool {
    let [px0, py0, px1, py1] = bounds_of(polygon);
    let [ax0, ay0, ax1, ay1] = area.bounds();
    if px1 < ax0 || ax1 < px0 || py1 < ay0 || ay1 < py0 {
        return false;
    }
    let outer = &polygon[0];
    if outer.iter().any(|&[x, y]| area.contains(x, y)) {
        return true;
    }
    let one = Boundary {
        polygons: vec![polygon.clone()],
    };
    if area
        .polygons
        .iter()
        .flat_map(|p| &p[0])
        .any(|&[x, y]| one.contains(x, y))
    {
        return true;
    }
    area.polygons.iter().flatten().any(|ring| {
        ring.windows(2)
            .any(|e| outer.windows(2).any(|f| cross(e[0], e[1], f[0], f[1])))
    })
}

/// One line of a declaration: the product (SIGPAC's code) and the part of the enclosure it covers.
pub struct Line {
    pub product: Option<i64>,
    /// Declared irrigated (`R`) or rainfed (`S`); `None` for an enclosure, or neither.
    pub irrigated: Option<bool>,
    pub part: Boundary,
}

/// The product declared on most of `shape`: the one under most of a grid of points over it.
pub fn main_product(lines: &[Line], shape: &Boundary) -> Option<i64> {
    const N: usize = 48;
    let [x0, y0, x1, y1] = shape.bounds();
    let mut counts: Vec<(i64, usize)> = Vec::new();
    for i in 0..N {
        for j in 0..N {
            let x = x0 + (x1 - x0) * (i as f64 + 0.5) / N as f64;
            let y = y0 + (y1 - y0) * (j as f64 + 0.5) / N as f64;
            if !shape.contains(x, y) {
                continue;
            }
            let Some(code) = lines
                .iter()
                .find(|l| l.part.contains(x, y))
                .and_then(|l| l.product)
            else {
                continue;
            };
            match counts.iter_mut().find(|(c, _)| *c == code) {
                Some((_, n)) => *n += 1,
                None => counts.push((code, 1)),
            }
        }
    }
    // The most points; of two as many, the lower code, so the answer is always the same.
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(c, _)| c)
}

impl SigpacOp {
    /// Every feature of the OGC API's `collection` over the extent of `area`, page by page;
    /// errors point at `at`.
    fn over(
        &self,
        collection: &str,
        area: &Boundary,
        filter: &str,
        at: &str,
    ) -> Result<Vec<Value>, Error> {
        let [w, s, e, n] = area.bounds();
        let url = |offset: usize| {
            format!(
                "{}/collections/{collection}/items?f=json&bbox={w},{s},{e},{n}&limit={PAGE}&offset={offset}{filter}",
                self.service.ogc
            )
        };
        let read = |offset: usize| -> Result<(Vec<Value>, Option<usize>), Error> {
            let url = url(offset);
            let page = self.service.json(&url).map_err(|e| unanswered(at, e))?;
            let features = page["features"].as_array().ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    at,
                    format!("SIGPAC answered {url} with no features"),
                    "SIGPAC may be down: try again later",
                )
            })?;
            let matched = page["numberMatched"].as_u64().map(|n| n as usize);
            Ok((features.clone(), matched))
        };
        let too_many = || {
            error(
                Code::InvalidParam,
                at,
                format!("the area holds more than {MOST} SIGPAC features"),
                "draw a smaller area, or ask for one `crop`",
            )
        };
        let (mut out, matched) = read(0)?;
        let Some(matched) = matched else {
            // No count: page by page until one comes empty.
            loop {
                let (page, _) = read(out.len())?;
                if page.is_empty() {
                    return Ok(out);
                }
                out.extend(page);
                if out.len() > MOST {
                    return Err(too_many());
                }
            }
        };
        if matched > MOST {
            return Err(too_many());
        }
        // The rest of the pages, a few at once (each answers `out.len()` features or fewer).
        let step = out.len().max(1);
        let offsets: Vec<usize> = (1..)
            .map(|k| k * step)
            .take_while(|o| *o < matched)
            .collect();
        for chunk in offsets.chunks(AT_ONCE) {
            let pages = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|&o| scope.spawn(move || read(o)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("a page read panicked"))
                    .collect::<Result<Vec<_>, _>>()
            })?;
            for (page, _) in pages {
                out.extend(page);
            }
        }
        // A page shorter than the first leaves a gap: read on from where the pages end.
        while out.len() < matched {
            let (page, _) = read(out.len())?;
            if page.is_empty() {
                break;
            }
            out.extend(page);
        }
        Ok(out)
    }

    /// The features of `collection` over `area` that overlap it, each once, as lines (a
    /// declaration's product, or none for an enclosure), of `crop` and `system` when given.
    fn lines(
        &self,
        collection: &str,
        area: &Boundary,
        crop: Option<i64>,
        system: System,
        at: &str,
    ) -> Result<Vec<Line>, Error> {
        let filter = crop.map_or(String::new(), |c| format!("&parc_producto={c}"));
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for feature in self.over(collection, area, &filter, at)? {
            let product = feature["properties"]["parc_producto"].as_i64();
            if !system.admits(&feature) || crop.is_some_and(|c| product != Some(c)) {
                continue;
            }
            // Pages that shift while they are read give a feature again.
            if !seen.insert(key(&feature)) {
                continue;
            }
            let polygons: Vec<Polygon> = polygons(&feature)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| overlaps(p, area))
                .collect();
            if !polygons.is_empty() {
                let irrigated = match feature["properties"]["parc_sistexp"].as_str() {
                    Some("R") => Some(true),
                    Some("S") => Some(false),
                    _ => None,
                };
                out.push(Line {
                    product,
                    irrigated,
                    part: Boundary { polygons },
                });
            }
        }
        Ok(out)
    }

    fn recinto(&self, params: &Params) -> Result<Vec<Polygon>, Error> {
        let at = "/params/reference";
        let reference = params
            .get("reference")
            .ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    at,
                    "no `reference` is given",
                    reference::fix(),
                )
            })
            .and_then(|v| {
                Reference::read(v)
                    .map_err(|why| error(Code::InvalidParam, at, why, reference::fix()))
            })?;
        let answer = self
            .service
            .json(&reference.url(&self.service.query))
            .map_err(|e| unanswered(at, e))?;
        let found: Vec<Polygon> = answer["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(polygons)
            .flatten()
            .collect();
        if found.is_empty() {
            return Err(error(
                Code::EmptyShape,
                at,
                format!("SIGPAC has no enclosure at `{}`", reference.word()),
                "check the reference in the SIGPAC viewer (sigpac.mapa.gob.es/fega/visor): province, municipality, aggregate, zone, polygon, parcel and enclosure",
            ));
        }
        Ok(found)
    }

    fn declared(&self, inputs: &[&Spec], params: &Params) -> Result<Vec<Polygon>, Error> {
        let area = boundary_of(inputs[0]);
        let system = system_of(params);
        let named = params
            .get("crop")
            .and_then(Value::as_str)
            .and_then(crops::by_word)
            .map(|p| p.code);
        let crop = match inputs.get(1) {
            None => named,
            Some(_) if named.is_some() => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/crop",
                    "`crop` is given and `like` is connected: the crop would be said twice",
                    "leave `crop` out to look for the crop of the shape on `like`, or disconnect `like`",
                ))
            }
            Some(like) => {
                let like = boundary_of(like);
                let lines = self.lines("cultivo_declarado", &like, None, System::Any, "/inputs/1")?;
                Some(main_product(&lines, &like).ok_or_else(|| {
                    error(
                        Code::EmptyShape,
                        "/inputs/1",
                        "nothing is declared for the CAP this campaign on the shape on `like`",
                        "connect a field that SIGPAC has a declared crop on, or write `crop`",
                    )
                })?)
            }
        };
        let found: Vec<Polygon> = self
            .lines("cultivo_declarado", &area, crop, system, "/inputs/0")?
            .into_iter()
            .flat_map(|l| l.part.polygons)
            .collect();
        if found.is_empty() {
            let what = crop
                .and_then(|c| crops::all().iter().find(|p| p.code == c))
                .map_or("anything".to_string(), |p| {
                    format!("`{}` ({})", p.word, p.code)
                });
            return Err(error(
                Code::EmptyShape,
                "/inputs/0",
                format!("no enclosure in the area is declared as {what} this campaign"),
                "pick another `crop` or `system`, leave them out for every declared crop, or draw a larger area",
            ));
        }
        Ok(found)
    }
}

fn system_of(params: &Params) -> System {
    params
        .get("system")
        .and_then(Value::as_str)
        .and_then(System::read)
        .unwrap_or(System::Any)
}

/// The area of a map of products: the shape connected, or the `boundary` it is given as when the
/// twin runs.
fn area_of(inputs: &[&Spec], params: &Params) -> Result<Boundary, Error> {
    if let Some(shape) = inputs.first().filter(|s| s.kind == Kind::Shape) {
        return Ok(boundary_of(shape));
    }
    let fix = "connect the area to read the declared products in (a shape)";
    let value = params
        .get("boundary")
        .ok_or_else(|| error(Code::WrongArity, "/inputs", "no area is connected", fix))?;
    Boundary::read(value)
        .map(|(b, _)| b)
        .map_err(|why| error(Code::InvalidParam, "/params/boundary", why, fix))
}

/// The pixel size of a map of products, in metres.
fn size_of(params: &Params) -> (String, f64) {
    let word = params
        .get("resolution")
        .and_then(Value::as_str)
        .unwrap_or(RESOLUTION)
        .to_string();
    let size = agrotwin_engine::grid::resolution_parts(&word).map_or(10.0, |(s, _)| s);
    (word, size)
}

impl Operator for SigpacOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let polygons = match self.what {
            What::Recinto => self.recinto(params)?,
            What::Declared => self.declared(inputs, params)?,
            What::Recintos => {
                let area = boundary_of(inputs[0]);
                let found: Vec<Polygon> = self
                    .lines("recintos", &area, None, System::Any, "/inputs/0")?
                    .into_iter()
                    .flat_map(|l| l.part.polygons)
                    .collect();
                if found.is_empty() {
                    return Err(error(
                        Code::EmptyShape,
                        "/inputs/0",
                        "SIGPAC has no enclosure in the area",
                        "draw the area over farmland in Spain",
                    ));
                }
                found
            }
            What::Products | What::Irrigation => {
                let area = area_of(inputs, params)?;
                let (resolution, size) = size_of(params);
                let crs = area.utm();
                let (_, bbox) = agrotwin_engine::field::grid(&area, &crs, &resolution)
                    .map_err(|(d, f)| error(Code::InvalidParam, "/params/resolution", d, f))?;
                let pixels =
                    ((bbox[2] - bbox[0]) / size).round() * ((bbox[3] - bbox[1]) / size).round();
                if pixels > MOST_PIXELS as f64 {
                    return Err(error(
                        Code::InvalidParam,
                        "/params/resolution",
                        format!("the map would have {pixels:.0} pixels of {resolution}"),
                        "make the pixels larger (`resolution: 20m`), or draw a smaller area",
                    ));
                }
                return Ok(Spec {
                    variable: None,
                    units: "1".to_string(),
                    kind: Kind::Pointwise,
                    freq: None,
                    crs: Some(crs),
                    resolution: Some(resolution),
                    bbox: Some(bbox),
                    points: None,
                    shape: None,
                });
            }
        };
        Ok(Geometry::Areas(Boundary { polygons }).spec())
    }

    fn whole(&self) -> bool {
        matches!(self.what, What::Products | What::Irrigation)
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "a SIGPAC shape is read when its node is added, and has no values",
            "report it: shapes are not computed",
        ))
    }

    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        if !self.whole() {
            return self.compute(inputs, params, window);
        }
        let failed = |e: Error| PluginError::new(e.detail, e.fix.join("; "));
        let area = area_of(&[], params).map_err(failed)?;
        let system = match self.what {
            What::Products => system_of(params),
            _ => System::Any,
        };
        let lines = self
            .lines("cultivo_declarado", &area, None, system, "/params/boundary")
            .map_err(failed)?;
        let crs = spec.crs.as_deref().expect("a map has its CRS");
        let bbox = spec.bbox.expect("a map has its extent");
        let (_, size) = size_of(params);
        let mut values = vec![f64::NAN; window.width * window.height];
        let moved = |b: &Boundary| b.to_crs(crs).map_err(|(d, f)| PluginError::new(d, f));
        for line in &lines {
            let value = match self.what {
                What::Products => line.product.map(|c| c as f64),
                _ => line.irrigated.map(|i| if i { 1.0 } else { 0.0 }),
            };
            let Some(code) = value else { continue };
            let part = moved(&line.part)?;
            let [x0, y0, x1, y1] = part.bounds();
            // The rows and columns of the window whose centres may fall inside the part.
            let col = |x: f64| ((x - bbox[0]) / size - 0.5 - window.x as f64).max(0.0);
            let row = |y: f64| ((bbox[3] - y) / size - 0.5 - window.y as f64).max(0.0);
            let (c0, c1) = (
                col(x0).floor() as usize,
                (col(x1).ceil() as usize + 1).min(window.width),
            );
            let (r0, r1) = (
                row(y1).floor() as usize,
                (row(y0).ceil() as usize + 1).min(window.height),
            );
            for r in r0..r1 {
                let y = bbox[3] - ((window.y + r) as f64 + 0.5) * size;
                for c in c0..c1 {
                    let x = bbox[0] + ((window.x + c) as f64 + 0.5) * size;
                    if part.contains(x, y) {
                        values[r * window.width + c] = code;
                    }
                }
            }
        }
        agrotwin_engine::field::mask(&mut values, &moved(&area)?, &bbox, size, window);
        Ok(values)
    }
}
