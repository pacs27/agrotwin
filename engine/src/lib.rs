//! agrotwin engine. All semantics live here (invariant 2); bindings only forward.

pub mod adapter;
pub mod cache;
pub mod catalog;
pub mod connector;
pub mod connectors;
pub mod describe;
pub mod exec;
pub mod expr;
pub mod field;
pub mod graph;
pub mod grid;
pub mod hub;
pub mod ir;
pub mod isoxml;
pub mod key;
pub mod kriging;
pub mod modbus;
pub mod model;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod openmeteo;
pub mod plan;
pub mod plugin;
pub mod points;
#[cfg(feature = "gdal")]
pub mod raster_io;
mod reproject;
pub mod scenario;
#[cfg(feature = "gdal")]
pub mod sentinel2;
pub mod shape;
pub mod sink;
pub mod stats;
pub mod time;
pub mod trigger;
pub mod twin;
pub mod units;
pub mod view;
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
