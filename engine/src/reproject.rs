//! Reprojection: a layer moved to a grid in another CRS (`core/reproject@1`). GDAL's warper does
//! the resampling and PROJ the coordinates (invariant 6); this module only works out which pixels
//! of the old grid a tile of the new one needs, so tiles stay independent. Needs `--features gdal`.

use crate::grid::{Grid, Method, Window};

/// One `core/reproject@1` node: the old grid and CRS, the new ones, and how pixels are filled.
#[derive(Debug, Clone)]
pub(crate) struct Reprojection {
    pub src: Grid,
    pub src_crs: String,
    pub dst: Grid,
    pub dst_crs: String,
    pub method: Method,
    /// New pixels per old pixel along x and y over the whole grid, so every tile resamples with
    /// the same kernel.
    scale: Option<[f64; 2]>,
}

/// Why a reprojection could not run, with what to do about it.
#[derive(Debug)]
pub(crate) struct Failure {
    pub detail: String,
    pub fix: String,
}

/// Whether this build can reproject.
pub(crate) const AVAILABLE: bool = cfg!(feature = "gdal");

/// Pixel corners along the edges of `region` of `grid`, in its CRS.
fn edge(grid: &Grid, region: Window) -> Vec<[f64; 2]> {
    let at = |col: usize, row: usize| {
        [
            grid.xmin + col as f64 * grid.res,
            grid.ymax - row as f64 * grid.res,
        ]
    };
    let mut points = Vec::with_capacity(2 * (region.width() + region.height() + 2));
    for col in region.x0..=region.x1 {
        points.push(at(col, region.y0));
        points.push(at(col, region.y1));
    }
    for row in region.y0..=region.y1 {
        points.push(at(region.x0, row));
        points.push(at(region.x1, row));
    }
    points
}

/// The box, in old pixels, that the edge of `region` of the new grid lands on.
fn footprint(r: &Reprojection, region: Window) -> Result<Option<[f64; 4]>, Failure> {
    let mut points = edge(&r.dst, region);
    transform(&r.dst_crs, &r.src_crs, &mut points)?;
    let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for [x, y] in points.into_iter().filter(|p| p[0].is_finite()) {
        let (u, v) = ((x - r.src.xmin) / r.src.res, (r.src.ymax - y) / r.src.res);
        (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
    }
    Ok((u0 <= u1).then_some([u0, u1, v0, v1]))
}

impl Reprojection {
    pub fn new(
        src: Grid,
        src_crs: String,
        dst: Grid,
        dst_crs: String,
        method: Method,
    ) -> Result<Self, Failure> {
        let mut r = Self {
            src,
            src_crs,
            dst,
            dst_crs,
            method,
            scale: None,
        };
        let whole = Window {
            x0: 0,
            y0: 0,
            x1: r.dst.width,
            y1: r.dst.height,
        };
        r.scale = footprint(&r, whole)?.and_then(|[u0, u1, v0, v1]| {
            let s = [
                r.dst.width as f64 / (u1 - u0),
                r.dst.height as f64 / (v1 - v0),
            ];
            s.iter().all(|v| v.is_finite() && *v > 0.0).then_some(s)
        });
        Ok(r)
    }

    /// The pixels of the old grid that `region` of the new one reads, or `None` when it falls
    /// outside the old grid (or outside where PROJ can carry it over). The edge of the region is
    /// carried to the old CRS and its box widened by the reach of the resampling kernel, which
    /// grows with how many old pixels fit in a new one.
    pub fn source_window(&self, region: Window) -> Result<Option<Window>, Failure> {
        let Some([u0, u1, v0, v1]) = footprint(self, region)? else {
            return Ok(None);
        };
        let ratio = ((u1 - u0) / region.width() as f64).max((v1 - v0) / region.height() as f64);
        let margin = 2.0 + (ratio - 1e-6).ceil();
        let clamp = |v: f64, n: usize| v.max(0.0).min(n as f64) as usize;
        let w = Window {
            x0: clamp(u0.floor() - margin, self.src.width),
            x1: clamp(u1.ceil() + margin, self.src.width),
            y0: clamp(v0.floor() - margin, self.src.height),
            y1: clamp(v1.ceil() + margin, self.src.height),
        };
        Ok((w.x0 < w.x1 && w.y0 < w.y1).then_some(w))
    }

    /// Values of `region` of the new grid from `values`, the pixels of `window` of the old one.
    /// A tile gives the pixels of the whole grid up to rounding (PROJ places each window from its
    /// own corner, nanometres apart).
    pub fn warp(
        &self,
        values: &[f64],
        window: Window,
        region: Window,
    ) -> Result<Vec<f64>, Failure> {
        let place = |g: &Grid, w: Window| {
            [
                g.xmin + w.x0 as f64 * g.res,
                g.res,
                0.0,
                g.ymax - w.y0 as f64 * g.res,
                0.0,
                -g.res,
            ]
        };
        warp(
            (values, window, place(&self.src, window), &self.src_crs),
            (region, place(&self.dst, region), &self.dst_crs),
            self.method,
            self.scale,
        )
    }
}

#[cfg(not(feature = "gdal"))]
fn unavailable() -> Failure {
    Failure {
        detail: "this engine was built without GDAL, which moves layers and points between CRSs"
            .to_string(),
        fix: "build the engine with `--features gdal` (the Python wheel has it by default)"
            .to_string(),
    }
}

#[cfg(feature = "gdal")]
pub(crate) fn transform(from: &str, to: &str, points: &mut [[f64; 2]]) -> Result<(), Failure> {
    agrotwin_gdal::transform(from, to, points).map_err(|e| Failure {
        detail: e.detail,
        fix: e.fix,
    })
}

#[cfg(not(feature = "gdal"))]
pub(crate) fn transform(_: &str, _: &str, _: &mut [[f64; 2]]) -> Result<(), Failure> {
    Err(unavailable())
}

type Placed<'a> = (&'a [f64], Window, [f64; 6], &'a str);

#[cfg(feature = "gdal")]
fn warp(
    (values, window, src_gt, src_crs): Placed,
    (region, dst_gt, dst_crs): (Window, [f64; 6], &str),
    method: Method,
    scale: Option<[f64; 2]>,
) -> Result<Vec<f64>, Failure> {
    use agrotwin_gdal::{Image, Resample};
    let src = Image {
        width: window.width(),
        height: window.height(),
        data: values.to_vec(),
        geo_transform: src_gt,
        projection_wkt: src_crs.to_string(),
    };
    let mut dst = Image {
        width: region.width(),
        height: region.height(),
        data: Vec::new(),
        geo_transform: dst_gt,
        projection_wkt: dst_crs.to_string(),
    };
    let method = match method {
        Method::Nearest => Resample::Nearest,
        Method::Bilinear => Resample::Bilinear,
        Method::Mean => Resample::Average,
        Method::Sum => Resample::Sum,
        Method::Min => Resample::Min,
        Method::Max => Resample::Max,
    };
    agrotwin_gdal::warp(&src, &mut dst, method, scale).map_err(|e| Failure {
        detail: e.detail,
        fix: e.fix,
    })?;
    Ok(dst.data)
}

#[cfg(not(feature = "gdal"))]
fn warp(
    _: Placed,
    _: (Window, [f64; 6], &str),
    _: Method,
    _: Option<[f64; 2]>,
) -> Result<Vec<f64>, Failure> {
    Err(unavailable())
}

#[cfg(all(test, feature = "gdal"))]
mod tests {
    use super::*;

    fn all(g: &Grid) -> Window {
        Window {
            x0: 0,
            y0: 0,
            x1: g.width,
            y1: g.height,
        }
    }

    /// 10 m pixels in ETRS89 / UTM 30N onto 10 m pixels of WGS 84 / UTM 30N shifted half a pixel:
    /// the two datums are within a metre here, so nearest picks the pixel under each centre.
    fn onto(dst: Grid, dst_crs: &str, method: Method) -> Reprojection {
        let src = Grid::new(&[500_000.0, 4_200_000.0, 500_200.0, 4_200_200.0], "10m").unwrap();
        Reprojection::new(src, "EPSG:25830".into(), dst, dst_crs.into(), method).unwrap()
    }

    fn shifted() -> Reprojection {
        let dst = Grid::new(&[500_050.0, 4_200_050.0, 500_150.0, 4_200_150.0], "10m").unwrap();
        onto(dst, "EPSG:32630", Method::Nearest)
    }

    #[test]
    fn the_window_covers_the_region_and_little_more() {
        let r = shifted();
        let w = r.source_window(all(&r.dst)).unwrap().unwrap();
        // The region is old columns and rows 5..15 (give or take the tenth of a millimetre
        // between the datums); the margin adds 3 a side, and a pixel more where it rounds out.
        assert!(w.x0 == 2 && w.y0 == 2 && (18..=19).contains(&w.x1), "{w:?}");
        assert!((18..=19).contains(&w.y1), "{w:?}");
        let far = Grid::new(&[600_000.0, 4_200_000.0, 600_100.0, 4_200_100.0], "10m").unwrap();
        let far = onto(far, "EPSG:32630", Method::Nearest);
        assert_eq!(far.source_window(all(&far.dst)).unwrap(), None);
    }

    #[test]
    fn tiles_give_the_same_pixels_as_the_whole() {
        let dst = Grid::new(&[-2.9998, 37.9478, -2.9983, 37.9493], "0.0001deg").unwrap();
        let r = onto(dst, "EPSG:4326", Method::Bilinear);
        let values: Vec<f64> = (0..r.src.width * r.src.height).map(|i| i as f64).collect();
        let run = |region: Window| {
            let w = r.source_window(region).unwrap().unwrap();
            let cut: Vec<f64> = (w.y0..w.y1)
                .flat_map(|row| (w.x0..w.x1).map(move |col| (row, col)))
                .map(|(row, col)| values[row * r.src.width + col])
                .collect();
            r.warp(&cut, w, region).unwrap()
        };
        let whole = run(all(&r.dst));
        assert!(whole.iter().all(|v| v.is_finite()), "{whole:?}");
        let (wd, ht) = (r.dst.width, r.dst.height);
        for side in [1, 4, 7] {
            for y in (0..ht).step_by(side) {
                for x in (0..wd).step_by(side) {
                    let region = Window {
                        x0: x,
                        y0: y,
                        x1: (x + side).min(wd),
                        y1: (y + side).min(ht),
                    };
                    let part = run(region);
                    for (k, v) in part.iter().enumerate() {
                        let (row, col) = (y + k / region.width(), x + k % region.width());
                        // Equal up to rounding: PROJ places each window from its own corner, a
                        // few nanometres apart.
                        let want = whole[row * wd + col];
                        assert!(
                            (v - want).abs() < 1e-6,
                            "tile {side} at {col},{row}: {v} vs {want}"
                        );
                    }
                }
            }
        }
    }
}
