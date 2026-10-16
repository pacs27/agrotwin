//! `twin-describe`: prints what the engine can build (ops, params, catalog, units, triggers) as
//! the JSON document of [`agrotwin_engine::describe`].

use std::sync::Arc;

use agrotwin_engine::catalog::Catalog;
use agrotwin_engine::describe::describe;
use agrotwin_engine::plugin::Registry;

fn main() {
    agrotwin_epanet::install();
    agrotwin_engine::dynamic::install_default();
    agrotwin_aquacrop::install();
    #[cfg(feature = "gdal")]
    agrotwin_gee::install();
    #[cfg(feature = "gdal")]
    agrotwin_cdse::install();
    #[cfg(feature = "gdal")]
    agrotwin_sigpac::install();
    #[cfg(feature = "gdal")]
    agrotwin_eucropmap::install();
    #[cfg(feature = "gdal")]
    agrotwin_drone::install();
    #[cfg(feature = "gdal")]
    agrotwin_whitebox::install();
    let doc = describe(&Catalog::builtin(), &Arc::new(Registry::new()));
    println!("{doc}");
}
