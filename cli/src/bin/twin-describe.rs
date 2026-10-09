//! `twin-describe`: prints what the engine can build (ops, params, catalog, units, triggers) as
//! the JSON document of [`agrotwin_engine::describe`].

use std::sync::Arc;

use agrotwin_engine::catalog::Catalog;
use agrotwin_engine::describe::describe;
use agrotwin_engine::plugin::Registry;

fn main() {
    agrotwin_hydraulics::install();
    let doc = describe(&Catalog::builtin(), &Arc::new(Registry::new()));
    println!("{doc}");
}
