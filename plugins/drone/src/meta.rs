//! What a camera wrote in a photograph: where it was, which band it is, how its camera sees and
//! what a multispectral camera's sensor read of the light. DJI writes all of it in its XMP
//! (`drone-dji:`, `Camera:`; the Mavic 3 Multispectral and P4 Multispectral image processing
//! guides list the fields); Parrot's Sequoia writes its bands and calibration in the `Camera:`
//! fields Pix4D defined; any other camera's position comes from its EXIF GPS tags.

use std::path::Path;

/// The band of a photograph.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// A colour photograph: red, green and blue in three channels.
    Rgb,
    Blue,
    Green,
    Red,
    RedEdge,
    Nir,
    /// One band the metadata does not name.
    Gray,
}

/// Every band, in the order a palette lists them.
pub const BANDS: &[Band] = &[
    Band::Rgb,
    Band::Blue,
    Band::Green,
    Band::Red,
    Band::RedEdge,
    Band::Nir,
    Band::Gray,
];

impl Band {
    /// The canonical word.
    pub fn word(self) -> &'static str {
        match self {
            Band::Rgb => "rgb",
            Band::Blue => "blue",
            Band::Green => "green",
            Band::Red => "red",
            Band::RedEdge => "red_edge",
            Band::Nir => "nir",
            Band::Gray => "gray",
        }
    }

    /// Reads a word, a DJI `BandName` or a common other name.
    pub fn read(text: &str) -> Option<Band> {
        let t = text.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        Some(match t.as_str() {
            "rgb" | "visible" | "colour" | "color" => Band::Rgb,
            "blue" | "b" => Band::Blue,
            "green" | "g" => Band::Green,
            "red" | "r" => Band::Red,
            "red_edge" | "rededge" | "re" => Band::RedEdge,
            "nir" | "near_infrared" | "nearinfrared" | "near_ir" => Band::Nir,
            "gray" | "grey" | "mono" | "panchromatic" => Band::Gray,
            _ => return None,
        })
    }

    /// The words of every band, for a fix.
    pub fn words() -> String {
        BANDS
            .iter()
            .map(|b| b.word())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What a multispectral sensor read of the light, to turn its levels into reflectance.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Light {
    /// Bits of a pixel's level (16 for DJI's TIFFs).
    pub bits: u32,
    /// The level of no light, in levels of `bits`.
    pub black: f64,
    /// The sensor's gain (`SensorGain`).
    pub gain: f64,
    /// Exposure time, microseconds.
    pub exposure: f64,
    /// The band's gain against the reference NIR sensor (`SensorGainAdjustment`, pCam).
    pub adjustment: f64,
    /// The sunlight sensor's reading of the band, already scaled (`Irradiance`).
    pub irradiance: Option<f64>,
    /// The vignetting polynomial `k[0..6]` in the distance from `center`, in pixels.
    pub vignetting: Vec<f64>,
    /// The centre of the vignetting, pixels from the top-left corner.
    pub center: [f64; 2],
}

/// What one photograph's metadata says.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub band: Band,
    /// What groups the photographs of one capture (one per band): DJI's `CaptureUUID`, else the
    /// time it was taken, else the file's name without its band.
    pub capture: String,
    pub lon: f64,
    pub lat: f64,
    /// Height above the ellipsoid or the sea, as the GPS gave it, metres.
    pub altitude: f64,
    /// Height above where it took off, metres, when the drone says.
    pub above_takeoff: Option<f64>,
    pub width: usize,
    pub height: usize,
    /// The camera: fx, fy, cx, cy in pixels (cx, cy from the top-left corner), when known.
    pub camera: Option<[f64; 4]>,
    /// The focal length in pixels the EXIF tags give (lens focal length and sensor size): a start
    /// for the alignment to refine, unlike a calibrated [`Meta::camera`].
    #[serde(default)]
    pub focal: Option<f64>,
    /// DJI's `CalibratedHMatrix`: from this band's image to the designed image of the camera.
    pub to_design: Option<[f64; 9]>,
    pub light: Option<Light>,
}

/// The value of XMP property `name` (any prefix), as an attribute (`ns:Name="v"`) or an element
/// (`<ns:Name>v</ns:Name>`).
pub fn xmp_value(xmp: &str, name: &str) -> Option<String> {
    let attr = format!(":{name}=\"");
    if let Some(at) = xmp.find(&attr) {
        let rest = &xmp[at + attr.len()..];
        return rest.find('"').map(|end| rest[..end].trim().to_string());
    }
    let open = format!(":{name}>");
    let at = xmp.find(&open)?;
    let rest = &xmp[at + open.len()..];
    let end = rest.find("</")?;
    Some(rest[..end].trim().to_string())
}

/// The items of an XMP list property (`<ns:Name><rdf:Seq><rdf:li>a</rdf:li>...`), or its one
/// value when it is not a list.
pub fn xmp_list(xmp: &str, name: &str) -> Vec<String> {
    let open = format!(":{name}>");
    let items = xmp.find(&open).and_then(|at| {
        let rest = &xmp[at + open.len()..];
        let body = &rest[..rest.find(&format!(":{name}>")).unwrap_or(rest.len())];
        body.contains("<rdf:li").then(|| {
            body.split("<rdf:li")
                .skip(1)
                .filter_map(|li| {
                    let v = &li[li.find('>')? + 1..];
                    Some(v[..v.find("</")?].trim().to_string())
                })
                .collect::<Vec<_>>()
        })
    });
    items.unwrap_or_else(|| xmp_value(xmp, name).into_iter().collect())
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .trim_start_matches('+')
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '°')
        .trim()
        .parse()
        .ok()
}

fn numbers(text: &str) -> Vec<f64> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter_map(number)
        .collect()
}

/// An EXIF rational list as GDAL writes it, `(37) (23) (12.5)`.
fn rationals(text: &str) -> Vec<f64> {
    text.split(['(', ')'])
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

fn exif<'a>(tags: &'a [String], name: &str) -> Option<&'a str> {
    let key = format!("EXIF_{name}=");
    tags.iter()
        .find_map(|t| t.strip_prefix(key.as_str()))
        .map(str::trim)
}

fn exif_degrees(tags: &[String], name: &str) -> Option<f64> {
    let parts = rationals(exif(tags, name)?);
    let value = match parts.as_slice() {
        [d, m, s, ..] => d + m / 60.0 + s / 3600.0,
        [d] => *d,
        _ => return None,
    };
    let sign = match exif(tags, &format!("{name}Ref")) {
        Some(r) if r.starts_with(['S', 'W', 's', 'w']) => -1.0,
        _ => 1.0,
    };
    Some(sign * value)
}

fn first(tags: &[String], name: &str) -> Option<f64> {
    exif(tags, name).map(rationals)?.first().copied()
}

/// The photograph's pixels per millimetre of the sensor, from the EXIF tags.
fn pixels_per_mm(tags: &[String], width: usize) -> Option<f64> {
    let unit = match exif(tags, "FocalPlaneResolutionUnit").map(str::trim) {
        Some("2") => 1.0 / 25.4,
        Some("3") => 0.1,
        Some("4") => 1.0,
        Some("5") => 1000.0,
        _ => return None,
    };
    let x = first(tags, "FocalPlaneXResolution").filter(|r| *r > 0.0)?;
    // The pitch is of the sensor's full image; a smaller photograph has wider pixels.
    let scale = first(tags, "PixelXDimension")
        .filter(|w| *w > 0.0)
        .map_or(1.0, |w| width as f64 / w);
    Some(x * unit * scale)
}

/// The focal length in pixels from the EXIF tags: the lens's focal length over the sensor's
/// pixel pitch, else its 35 mm equivalent over the image's diagonal.
fn exif_focal(tags: &[String], width: usize, height: usize) -> Option<f64> {
    let mm = first(tags, "FocalLength").filter(|f| *f > 0.0);
    if let (Some(mm), Some(per_mm)) = (mm, pixels_per_mm(tags, width)) {
        return Some(mm * per_mm);
    }
    let f35 = first(tags, "FocalLengthIn35mmFilm").filter(|f| *f > 0.0)?;
    let diagonal = ((width * width + height * height) as f64).sqrt();
    Some(f35 * diagonal / 43.267)
}

/// The file's name without the band DJI adds (`_MS_NIR`, `_D`) and its extension.
fn stem(file: &str) -> String {
    let base = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    for suffix in [
        "_MS_NIR", "_MS_RE", "_MS_R", "_MS_G", "_MS_B", "_D", "_V", "_T",
    ] {
        if let Some(s) = base.strip_suffix(suffix) {
            return s.to_string();
        }
    }
    base
}

/// Reads a photograph's metadata. `None` for a file with no position (not a drone's photograph).
pub fn read(path: &Path) -> Result<Option<Meta>, String> {
    let file = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (width, height, count) = agrotwin_gdal::size(path).map_err(|e| e.detail)?;
    let xmp = agrotwin_gdal::metadata(path, "xml:XMP")
        .map_err(|e| e.detail)?
        .join("\n");
    let tags = agrotwin_gdal::metadata(path, "").map_err(|e| e.detail)?;
    let x = |name: &str| xmp_value(&xmp, name);
    let xn = |name: &str| x(name).as_deref().and_then(number);
    let lat = xn("GpsLatitude").or_else(|| exif_degrees(&tags, "GPSLatitude"));
    // Older DJI firmware writes `GpsLongtitude`.
    let lon = xn("GpsLongitude")
        .or_else(|| xn("GpsLongtitude"))
        .or_else(|| exif_degrees(&tags, "GPSLongitude"));
    let (Some(lat), Some(lon)) = (lat, lon) else {
        return Ok(None);
    };
    let altitude = xn("AbsoluteAltitude")
        .or_else(|| {
            exif(&tags, "GPSAltitude")
                .map(rationals)
                .and_then(|v| v.first().copied())
        })
        .unwrap_or(0.0);
    // One band's name, or a colour camera's three (`Red`, `Green`, `Blue`).
    let names = xmp_list(&xmp, "BandName");
    let band = match names.as_slice() {
        [name] => Band::read(name)
            .ok_or_else(|| format!("{file}: the band `{name}` is not one of {}", Band::words()))?,
        [_, _, ..] => Band::Rgb,
        [] if count >= 3 => Band::Rgb,
        [] => Band::Gray,
    };
    let capture = x("CaptureUUID")
        .filter(|u| !u.is_empty())
        .or_else(|| {
            let time = exif(&tags, "DateTimeOriginal")?;
            let sub = exif(&tags, "SubSecTimeOriginal").unwrap_or("");
            Some(format!("{time}.{sub}"))
        })
        .unwrap_or_else(|| stem(&file));
    // The camera DJI calibrated: fx, fy and the centre's offset from the designed centre.
    let design = [
        xn("CalibratedOpticalCenterX"),
        xn("CalibratedOpticalCenterY"),
    ];
    // Pix4D's fields (Sequoia): focal length and principal point in millimetres of the sensor.
    let pix4d = || {
        let per_mm = pixels_per_mm(&tags, width)?;
        let f = xn("PerspectiveFocalLength")?;
        let pp = numbers(&x("PrincipalPoint")?);
        (pp.len() == 2).then(|| [f * per_mm, f * per_mm, pp[0] * per_mm, pp[1] * per_mm])
    };
    let camera = x("DewarpData")
        .and_then(|d| {
            let values = numbers(d.split_once(';').map_or(d.as_str(), |(_, v)| v));
            let center = match design {
                [Some(cx), Some(cy)] => [cx, cy],
                _ => [width as f64 / 2.0, height as f64 / 2.0],
            };
            (values.len() >= 4).then(|| {
                [
                    values[0],
                    values[1],
                    center[0] + values[2],
                    center[1] + values[3],
                ]
            })
        })
        .or_else(pix4d);
    let to_design = x("CalibratedHMatrix").and_then(|h| {
        let v = numbers(&h);
        <[f64; 9]>::try_from(v.as_slice()).ok()
    });
    let light = match (xn("BlackLevel"), xn("SensorGain"), xn("ExposureTime")) {
        (Some(black), Some(gain), Some(exposure)) if band != Band::Rgb => Some(Light {
            bits: if count == 1 && file.to_ascii_lowercase().ends_with(".jpg") {
                8
            } else {
                16
            },
            black,
            gain,
            exposure,
            adjustment: xn("SensorGainAdjustment").unwrap_or(1.0),
            irradiance: xn("Irradiance"),
            vignetting: x("VignettingData").map(|v| numbers(&v)).unwrap_or_default(),
            center: match design {
                [Some(cx), Some(cy)] => [cx, cy],
                _ => [width as f64 / 2.0, height as f64 / 2.0],
            },
        }),
        _ => None,
    };
    Ok(Some(Meta {
        band,
        capture,
        lon,
        lat,
        altitude,
        above_takeoff: xn("RelativeAltitude"),
        width,
        height,
        camera,
        focal: exif_focal(&tags, width, height),
        to_design,
        light,
    }))
}

/// The XMP a DJI multispectral camera writes, with the fields this plugin reads: for tests and
/// synthetic flights.
pub fn dji_xmp(meta: &Meta) -> String {
    let mut fields = vec![
        format!("drone-dji:GpsLatitude=\"{:+.9}\"", meta.lat),
        format!("drone-dji:GpsLongitude=\"{:+.9}\"", meta.lon),
        format!("drone-dji:AbsoluteAltitude=\"{:+.3}\"", meta.altitude),
        format!("drone-dji:CaptureUUID=\"{}\"", meta.capture),
    ];
    if let Some(h) = meta.above_takeoff {
        fields.push(format!("drone-dji:RelativeAltitude=\"{h:+.3}\""));
    }
    if meta.band != Band::Rgb && meta.band != Band::Gray {
        let name = match meta.band {
            Band::Blue => "Blue",
            Band::Green => "Green",
            Band::Red => "Red",
            Band::RedEdge => "RedEdge",
            _ => "NIR",
        };
        fields.push(format!("Camera:BandName=\"{name}\""));
    }
    if let Some([fx, fy, cx, cy]) = meta.camera {
        let (w, h) = (meta.width as f64 / 2.0, meta.height as f64 / 2.0);
        fields.push(format!("drone-dji:CalibratedOpticalCenterX=\"{w}\""));
        fields.push(format!("drone-dji:CalibratedOpticalCenterY=\"{h}\""));
        fields.push(format!(
            "drone-dji:DewarpData=\"2026-01-01;{fx},{fy},{},{},0,0,0,0,0\"",
            cx - w,
            cy - h
        ));
    }
    if let Some(h) = &meta.to_design {
        let v: Vec<String> = h.iter().map(|x| format!("{x:e}")).collect();
        fields.push(format!("drone-dji:CalibratedHMatrix=\"{}\"", v.join(", ")));
    }
    if let Some(l) = &meta.light {
        fields.push(format!("drone-dji:BlackLevel=\"{}\"", l.black));
        fields.push(format!("drone-dji:SensorGain=\"{}\"", l.gain));
        fields.push(format!("drone-dji:ExposureTime=\"{}\"", l.exposure));
        fields.push(format!(
            "drone-dji:SensorGainAdjustment=\"{}\"",
            l.adjustment
        ));
        if let Some(i) = l.irradiance {
            fields.push(format!("drone-dji:Irradiance=\"{i}\""));
        }
        if !l.vignetting.is_empty() {
            let k: Vec<String> = l.vignetting.iter().map(|v| format!("{v:e}")).collect();
            fields.push(format!("drone-dji:VignettingData=\"{}\"", k.join(", ")));
        }
    }
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:drone-dji=\"http://www.dji.com/drone-dji/1.0/\" xmlns:Camera=\"http://pix4d.com/camera/1.0/\" {}/></rdf:RDF></x:xmpmeta>",
        fields.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_reads_attributes_and_elements() {
        let xmp = r#"<rdf:Description drone-dji:GpsLatitude="+37.5" Camera:BandName="NIR"><drone-dji:Irradiance>2000.5</drone-dji:Irradiance></rdf:Description>"#;
        assert_eq!(xmp_value(xmp, "GpsLatitude").as_deref(), Some("+37.5"));
        assert_eq!(xmp_value(xmp, "BandName").as_deref(), Some("NIR"));
        assert_eq!(xmp_value(xmp, "Irradiance").as_deref(), Some("2000.5"));
        assert_eq!(xmp_value(xmp, "Gps"), None);
    }

    #[test]
    fn xmp_lists_read_their_items() {
        let xmp = "<Camera:BandName>\n<rdf:Seq>\n<rdf:li>Red</rdf:li>\n<rdf:li>Green</rdf:li>\n<rdf:li>Blue</rdf:li>\n</rdf:Seq>\n</Camera:BandName><Camera:Other>x</Camera:Other>";
        assert_eq!(xmp_list(xmp, "BandName"), ["Red", "Green", "Blue"]);
        assert_eq!(xmp_list(r#"Camera:BandName="NIR""#, "BandName"), ["NIR"]);
        assert!(xmp_list(xmp, "Missing").is_empty());
    }

    #[test]
    fn bands_read_dji_names_and_words() {
        for (text, band) in [
            ("NIR", Band::Nir),
            ("RedEdge", Band::RedEdge),
            (" red edge ", Band::RedEdge),
            ("Green", Band::Green),
        ] {
            assert_eq!(Band::read(text), Some(band), "{text}");
        }
        assert_eq!(Band::read("thermal"), None);
    }

    #[test]
    fn exif_degrees_have_their_hemisphere() {
        let tags = vec![
            "EXIF_GPSLatitude=(37) (30) (36)".to_string(),
            "EXIF_GPSLatitudeRef=N".to_string(),
            "EXIF_GPSLongitude=(4) (15) (0)".to_string(),
            "EXIF_GPSLongitudeRef=W".to_string(),
        ];
        assert!((exif_degrees(&tags, "GPSLatitude").unwrap() - 37.51).abs() < 1e-9);
        assert!((exif_degrees(&tags, "GPSLongitude").unwrap() + 4.25).abs() < 1e-9);
    }

    #[test]
    fn exif_gives_a_focal_length_in_pixels() {
        let tags = vec![
            "EXIF_FocalLength=(4.88)".to_string(),
            "EXIF_FocalPlaneResolutionUnit=4".to_string(),
            "EXIF_FocalPlaneXResolution=(746.269)".to_string(),
            "EXIF_PixelXDimension=4608".to_string(),
        ];
        let f = exif_focal(&tags, 4608, 3456).unwrap();
        assert!((f - 3641.8).abs() < 0.1, "{f}");
        assert!((exif_focal(&tags, 2304, 1728).unwrap() - f / 2.0).abs() < 1e-9);
        let f35 = vec!["EXIF_FocalLengthIn35mmFilm=28".to_string()];
        assert!((exif_focal(&f35, 4000, 3000).unwrap() - 3235.7).abs() < 0.1);
        assert_eq!(exif_focal(&[], 4000, 3000), None);
    }

    #[test]
    fn captures_group_by_name_without_band() {
        assert_eq!(stem("DJI_20240101_0001_MS_NIR.TIF"), "DJI_20240101_0001");
        assert_eq!(stem("DJI_20240101_0001_D.JPG"), "DJI_20240101_0001");
    }
}
