//! The `isoxml/write@1` sink: a grid layer as an ISO 11783-10 (ISOXML) prescription a task
//! controller can run. It writes a `TASKDATA` folder with one planned task, one product and a
//! grid of type 2 (one 32-bit value per cell), zipped:
//!
//! ```text
//! TASKDATA/TASKDATA.XML   <ISO11783_TaskData> with PDT, TSK > TZN > PDV and TSK > GRD
//! TASKDATA/GRD00001.BIN   the cells, south row first, west to east, little-endian i32
//! ```
//!
//! The value is a setpoint rate under the DDI of `catalog/ddi.yaml` whose units measure what the
//! layer measures (kg/ha is mass per area: DDI 6, in mg/m²), converted to the DDI units and
//! divided by its resolution. A cell with no data is written as 0: nothing is applied there.
//! ISOXML places a grid in WGS 84 degrees, so the layer must be on an `EPSG:4326` grid.

use std::io::Write;
use std::path::Path;

use serde::Deserialize;

use crate::connector::Georef;
use crate::exec::{Code, Error, Raster};
use crate::units::Unit;

const SOURCE: &str = include_str!("../../catalog/ddi.yaml");

/// One ISOBUS data dictionary entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ddi {
    pub ddi: u16,
    pub name: String,
    /// UCUM.
    pub units: String,
    pub resolution: f64,
    pub source: String,
}

#[derive(Deserialize)]
struct File {
    ddi: Vec<Ddi>,
}

/// The DDIs the sink can write, in the order they are tried.
pub fn ddis() -> Vec<Ddi> {
    static DDIS: std::sync::OnceLock<Vec<Ddi>> = std::sync::OnceLock::new();
    DDIS.get_or_init(|| {
        let file: File =
            serde_yaml_ng::from_str(SOURCE).expect("embedded catalog/ddi.yaml must be valid");
        file.ddi
    })
    .clone()
}

/// The DDI a layer in `units` is written under: `ddi` when given, else the first whose units
/// measure the same quantity. `Err` says why none fits.
pub fn ddi_for(units: &str, ddi: Option<u16>) -> Result<Ddi, String> {
    let unit = Unit::parse(units).map_err(|e| e.detail)?;
    let all = ddis();
    let list = || {
        all.iter()
            .map(|d| format!("{} ({}, {})", d.ddi, d.name, d.units))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let fits = |d: &Ddi| Unit::parse(&d.units).is_ok_and(|u| u.compatible(&unit));
    match ddi {
        Some(n) => match all.iter().find(|d| d.ddi == n) {
            Some(d) if fits(d) => Ok(d.clone()),
            Some(d) => Err(format!(
                "DDI {n} is in {}, which `{units}` cannot be converted to",
                d.units
            )),
            None => Err(format!("DDI {n} is not one the sink writes: {}", list())),
        },
        None => all.iter().find(|d| fits(d)).cloned().ok_or_else(|| {
            format!(
                "`{units}` is not a rate per area of any DDI the sink writes: {}",
                list()
            )
        }),
    }
}

fn bad(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// What the prescription says besides its values.
#[derive(Debug, Clone)]
pub struct Prescription<'a> {
    /// The task's name.
    pub task: &'a str,
    /// The product applied.
    pub product: &'a str,
    /// The units of the layer.
    pub units: &'a str,
    pub ddi: &'a Ddi,
}

/// `TASKDATA.XML` and `GRD00001.BIN` for `raster` on the grid `georef` (EPSG:4326, north up).
pub fn taskdata(
    raster: &Raster,
    georef: &Georef,
    p: &Prescription,
) -> Result<(String, Vec<u8>), Error> {
    let t = georef.geo_transform;
    if t[2] != 0.0 || t[4] != 0.0 || t[5] >= 0.0 {
        return Err(bad(
            "the grid is rotated or not north up".to_string(),
            "regrid the layer to a north-up EPSG:4326 grid",
        ));
    }
    let from = Unit::parse(p.units).map_err(|e| bad(e.detail, "give the layer UCUM units"))?;
    let to = Unit::parse(&p.ddi.units).expect("the catalog's DDI units are UCUM");
    let mut bin = Vec::with_capacity(raster.data.len() * 4);
    for row in (0..raster.height).rev() {
        for col in 0..raster.width {
            let v = raster.data[row * raster.width + col];
            let raw = if v.is_nan() {
                0.0
            } else {
                let x = from.convert(v, &to).map_err(|e| bad(e.detail, &e.fix))?;
                (x / p.ddi.resolution).round()
            };
            if !(0.0..=f64::from(i32::MAX)).contains(&raw) {
                return Err(bad(
                    format!(
                        "{v} {} at row {row}, column {col} is not a rate DDI {} can hold",
                        p.units, p.ddi.ddi
                    ),
                    "clip the layer to the rates the machine can apply (`.clip(min=0)`)",
                ));
            }
            bin.extend_from_slice(&(raw as i32).to_le_bytes());
        }
    }
    let south = t[3] + raster.height as f64 * t[5];
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ISO11783_TaskData VersionMajor="4" VersionMinor="3" ManagementSoftwareManufacturer="agrotwin" ManagementSoftwareVersion="{version}" DataTransferOrigin="1">
<PDT A="PDT1" B="{product}"/>
<TSK A="TSK1" B="{task}" G="1">
<TZN A="1" B="{task}">
<PDV A="{ddi:04X}" B="0" C="PDT1"/>
</TZN>
<GRD A="{south}" B="{west}" C="{north_size}" D="{east_size}" E="{width}" F="{height}" G="GRD00001" H="{len}" I="2" J="1"/>
</TSK>
</ISO11783_TaskData>
"#,
        version = env!("CARGO_PKG_VERSION"),
        product = escape(p.product),
        task = escape(p.task),
        ddi = p.ddi.ddi,
        west = t[0],
        north_size = -t[5],
        east_size = t[1],
        width = raster.width,
        height = raster.height,
        len = bin.len(),
    );
    Ok((xml, bin))
}

/// Text as an XML attribute value.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes the prescription as a zip holding the `TASKDATA` folder.
pub fn write(
    path: impl AsRef<Path>,
    raster: &Raster,
    georef: &Georef,
    p: &Prescription,
) -> Result<(), Error> {
    let (xml, bin) = taskdata(raster, georef, p)?;
    let zip = zip(&[
        ("TASKDATA/TASKDATA.XML", xml.as_bytes()),
        ("TASKDATA/GRD00001.BIN", &bin),
    ]);
    let path = path.as_ref();
    std::fs::File::create(path)
        .and_then(|mut f| f.write_all(&zip))
        .map_err(|e| {
            bad(
                format!("cannot write {}: {e}", path.display()),
                "check that the folder exists and is writable",
            )
        })
}

/// A zip archive of `files`, stored without compression (task controllers read it as is).
pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        // Version needed, flags, method (stored), time, date (1980-01-01, for the same bytes
        // from the same layer).
        let common = |buf: &mut Vec<u8>| {
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0x21u16.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        common(&mut central);
        central.extend_from_slice(&[0; 6]); // comment length, disk, internal attributes
        central.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    let count = files.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // disk numbers
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// CRC-32 (IEEE), as zip uses it.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    // Eight bytes at a time through eight tables (slicing-by-8): the same CRC as bit by bit.
    let t = &CRC_TABLES;
    let mut crc = !0u32;
    let mut words = data.chunks_exact(8);
    for w in &mut words {
        let lo = crc ^ u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        crc = t[7][(lo & 0xff) as usize]
            ^ t[6][((lo >> 8) & 0xff) as usize]
            ^ t[5][((lo >> 16) & 0xff) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][w[4] as usize]
            ^ t[2][w[5] as usize]
            ^ t[1][w[6] as usize]
            ^ t[0][w[7] as usize];
    }
    for &b in words.remainder() {
        crc = (crc >> 8) ^ t[0][((crc ^ u32::from(b)) & 0xff) as usize];
    }
    !crc
}

/// `CRC_TABLES[0]` is the CRC of each byte; `[k]` that of a byte followed by `k` zero bytes.
static CRC_TABLES: [[u32; 256]; 8] = crc_tables();

const fn crc_tables() -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut j = 1;
    while j < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[j - 1][i];
            t[j][i] = (prev >> 8) ^ t[0][(prev & 0xff) as usize];
            i += 1;
        }
        j += 1;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crc_by_tables_is_the_crc_bit_by_bit() {
        let bitwise = |data: &[u8]| {
            let mut crc = !0u32;
            for b in data {
                crc ^= u32::from(*b);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        };
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let data: Vec<u8> = (0..1000u32).map(|k| (k * 31 % 251) as u8).collect();
        for n in [0, 1, 7, 8, 9, 63, 1000] {
            assert_eq!(crc32(&data[..n]), bitwise(&data[..n]), "{n} bytes");
        }
    }

    #[test]
    fn the_catalog_ddis_and_how_a_layer_finds_its_own() {
        let all = ddis();
        assert_eq!(
            all.iter().map(|d| d.ddi).collect::<Vec<_>>(),
            [6, 1, 11],
            "each checked against isobus.net"
        );
        assert_eq!(ddi_for("kg/ha", None).unwrap().ddi, 6);
        assert_eq!(ddi_for("L/ha", None).unwrap().ddi, 1);
        assert_eq!(ddi_for("/m2", None).unwrap().ddi, 11);
        assert_eq!(ddi_for("mm", Some(1)).unwrap().ddi, 1);
        assert!(ddi_for("1", None)
            .unwrap_err()
            .contains("not a rate per area"));
        assert!(ddi_for("kg/ha", Some(1))
            .unwrap_err()
            .contains("cannot be converted"));
        assert!(ddi_for("kg/ha", Some(2)).unwrap_err().contains("not one"));
    }

    #[test]
    fn a_grid_becomes_a_type_2_grid_from_the_south() {
        // 2 columns × 2 rows of 0.5°, north row first: 120 kg/ha and nodata, then 80 and 100.
        let raster = Raster::new(2, 2, vec![120.0, f64::NAN, 80.0, 100.0]).unwrap();
        let georef = Georef {
            geo_transform: [-4.0, 0.5, 0.0, 38.0, 0.0, -0.5],
            projection_wkt: "EPSG:4326".to_string(),
        };
        let ddi = ddi_for("kg/ha", None).unwrap();
        let p = Prescription {
            task: "n <dose>",
            product: "UAN-32",
            units: "kg/ha",
            ddi: &ddi,
        };
        let (xml, bin) = taskdata(&raster, &georef, &p).unwrap();
        let cells: Vec<i32> = bin
            .chunks(4)
            .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        // 1 kg/ha = 100 mg/m²; the south row first; nodata applies nothing.
        assert_eq!(cells, [8000, 10000, 12000, 0]);
        assert!(xml.contains(r#"<PDV A="0006" B="0" C="PDT1"/>"#), "{xml}");
        assert!(xml.contains(r#"<GRD A="37" B="-4" C="0.5" D="0.5" E="2" F="2" G="GRD00001" H="16" I="2" J="1"/>"#), "{xml}");
        assert!(xml.contains(r#"B="n &lt;dose&gt;""#));

        let negative = Raster::new(1, 1, vec![-1.0]).unwrap();
        let e = taskdata(&negative, &georef, &p).unwrap_err();
        assert!(e.fix.contains("clip"), "{e:?}");
    }

    #[test]
    fn crc_and_zip_are_the_standard_ones() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let z = zip(&[("a.txt", b"hi")]);
        assert_eq!(&z[..4], b"PK\x03\x04");
        let end = z.len() - 22;
        assert_eq!(&z[end..end + 4], b"PK\x05\x06");
        // The central directory is where the end record says, and fills the space up to it.
        let word = |at: usize| u32::from_le_bytes(z[at..at + 4].try_into().unwrap()) as usize;
        let (size, start) = (word(end + 12), word(end + 16));
        assert_eq!(&z[start..start + 4], b"PK\x01\x02");
        assert_eq!(start + size, end);
        assert_eq!(size, 46 + "a.txt".len());
    }
}
