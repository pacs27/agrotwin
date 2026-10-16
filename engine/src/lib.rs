//! agrotwin engine. All semantics live here (invariant 2); bindings only forward.

pub mod adapter;
pub mod align;
pub mod cache;
pub mod catalog;
#[cfg(feature = "gdal")]
pub mod chirps;
pub mod code;
pub mod connector;
pub mod connectors;
pub mod debug;
#[cfg(feature = "gdal")]
pub mod dem;
pub mod describe;
pub mod dynamic;
pub mod endpoint;
pub mod exec;
pub mod expr;
pub mod field;
pub mod flow;
pub mod graph;
pub mod grid;
pub mod gridded;
#[cfg(feature = "gdal")]
pub mod hls;
pub mod hub;
pub mod hydro;
pub mod inject;
pub mod ir;
pub mod isoxml;
pub mod key;
pub mod kriging;
#[cfg(feature = "gdal")]
pub mod landsat;
pub mod live;
pub mod logic;
pub mod map_page;
pub mod modbus;
pub mod model;
pub mod narrow;
pub mod nasapower;
mod near;
pub mod next;
pub mod notify;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod openmeteo;
pub mod outputs;
pub mod plan;
pub mod plugin;
pub mod pnoa;
pub mod points;
pub mod prescription;
#[cfg(feature = "gdal")]
pub mod raster_io;
pub mod rasterops;
pub mod reach;
pub mod reproject;
pub mod resources;
pub mod run;
pub mod sandbox;
pub mod sar;
pub mod scenario;
pub mod scene3d;
#[cfg(feature = "gdal")]
pub mod scenes;
#[cfg(feature = "gdal")]
pub mod sentinel1;
#[cfg(feature = "gdal")]
pub mod sentinel2;
pub mod setting;
pub mod shape;
pub mod sink;
pub mod soilgrids;
pub mod spectral;
#[cfg(feature = "gdal")]
pub mod stac;
pub mod stats;
pub mod terrain;
pub mod time;
pub mod trigger;
pub mod twin;
pub mod units;
pub mod view;
pub mod wasm;
pub mod zones;

/// Version of the engine crate, as reported to every binding.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_semver_like() {
        assert_eq!(version().split('.').count(), 3);
    }
}
