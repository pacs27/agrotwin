//! A multispectral photograph's levels as reflectance, following the formulas of DJI's image
//! processing guides (Mavic 3 Multispectral, 2023; P4 Multispectral, 2020):
//!
//! - the sensor's signal: `(I - black) / 2^bits / (gain * exposure / 1e6)`, the level above the
//!   sensor's black level, per unit of gain and second of exposure;
//! - vignetting: the signal times `1 + k0 r + k1 r^2 + ... + k5 r^6`, `r` the distance in pixels
//!   from the vignetting centre (the guide applies it before the black level is taken off; here
//!   it applies to the light only, above the black level);
//! - the band against the reference NIR sensor: times `SensorGainAdjustment` (pCam);
//! - over the sunlight sensor: divided by `Irradiance` (the sensor's reading, already scaled by
//!   its own pLS).
//!
//! What comes out is the reflectance times one constant shared by every band (the guide's
//! `ρ_NIR`): ratios of bands (NDVI, NDRE, GNDVI) are the reflectances' own; absolute values
//! need a calibration panel.

use crate::meta::Light;

/// Over the sunlight sensor, or the camera's signal alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Sun,
    None,
}

impl Over {
    pub fn word(self) -> &'static str {
        match self {
            Over::Sun => "sun",
            Over::None => "none",
        }
    }

    pub fn read(text: &str) -> Option<Over> {
        let t = text.trim().to_ascii_lowercase().replace(['-', '_'], " ");
        Some(match t.as_str() {
            "sun" | "sunlight" | "sunlight sensor" | "sun sensor" | "irradiance" | "dls" => {
                Over::Sun
            }
            "none" | "camera" | "no" | "off" => Over::None,
            _ => return None,
        })
    }
}

/// What turns the levels of one photograph into reflectance: one factor and the vignetting.
#[derive(Debug, Clone, PartialEq)]
pub struct Correction {
    black: f64,
    factor: f64,
    vignetting: Vec<f64>,
    center: [f64; 2],
}

impl Correction {
    /// The correction of a photograph whose sensor read `light`. Err when `over` is `Sun` and the
    /// photograph has no sunlight sensor reading.
    pub fn new(light: &Light, over: Over) -> Result<Self, &'static str> {
        let scale = 2f64.powi(light.bits as i32);
        let mut factor = light.adjustment / (scale * light.gain * light.exposure / 1e6);
        if over == Over::Sun {
            match light.irradiance {
                Some(i) if i > 0.0 => factor /= i,
                _ => return Err("the photograph has no sunlight sensor reading"),
            }
        }
        Ok(Self {
            black: light.black,
            factor,
            vignetting: light.vignetting.clone(),
            center: light.center,
        })
    }

    /// The reflectance (times the shared constant) of level `level` at pixel `uv` (pixels from
    /// the top-left corner).
    pub fn apply(&self, level: f64, uv: [f64; 2]) -> f64 {
        let r = ((uv[0] - self.center[0]).powi(2) + (uv[1] - self.center[1]).powi(2)).sqrt();
        let mut v = 1.0;
        let mut rp = 1.0;
        for k in &self.vignetting {
            rp *= r;
            v += k * rp;
        }
        (level - self.black) * v * self.factor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Light {
        Light {
            bits: 16,
            black: 3200.0,
            gain: 1.0,
            exposure: 1000.0,
            adjustment: 1.0,
            irradiance: Some(2.0),
            vignetting: vec![0.0, 1e-6],
            center: [100.0, 100.0],
        }
    }

    #[test]
    fn levels_over_black_per_gain_and_second_and_over_the_sun() {
        let c = Correction::new(&light(), Over::Sun).unwrap();
        // At the centre: (68736 - 3200) / 65536 / (1 * 0.001) / 2 = 500.
        assert!((c.apply(68736.0, [100.0, 100.0]) - 500.0).abs() < 1e-9);
        // 1000 pixels away the vignetting doubles it.
        assert!((c.apply(68736.0, [1100.0, 100.0]) - 1000.0).abs() < 1e-9);
        let none = Correction::new(&light(), Over::None).unwrap();
        assert!((none.apply(68736.0, [100.0, 100.0]) - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn the_sun_needs_its_sensor() {
        let l = Light {
            irradiance: None,
            ..light()
        };
        assert!(Correction::new(&l, Over::Sun).is_err());
        assert!(Correction::new(&l, Over::None).is_ok());
    }

    #[test]
    fn words_read_their_other_names() {
        assert_eq!(Over::read(" Sunlight sensor "), Some(Over::Sun));
        assert_eq!(Over::read("DLS"), Some(Over::Sun));
        assert_eq!(Over::read("camera"), Some(Over::None));
        assert_eq!(Over::read("moon"), None);
    }
}
