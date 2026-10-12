//! Writes a synthetic multispectral flight over a vineyard (green, red and near infrared, DJI-style
//! TIFFs with their XMP) into a folder, to try the drone plugin without a drone:
//!
//!     cargo run -p agrotwin-drone --example synthetic_flight -- ~/agrotwin/flights/synthetic

use agrotwin_drone::meta::Band;
use agrotwin_drone::synthetic::{fly, Plan};

fn main() {
    let Some(folder) = std::env::args().nth(1) else {
        eprintln!("usage: synthetic_flight <folder>");
        std::process::exit(2);
    };
    // 10 x 8 captures 7 m apart from 40 m: 640 x 480 photographs of 5 cm pixels (32 x 24 m),
    // 78% overlap side to side and 70% forward.
    let plan = Plan {
        cols: 10,
        rows: 8,
        spacing: 7.0,
        height: 40.0,
        size: (640, 480),
        f: 800.0,
    };
    match fly(
        std::path::Path::new(&folder),
        plan,
        &[Band::Green, Band::Red, Band::Nir],
    ) {
        Ok(views) => println!("{} captures, 3 bands, in {folder}", views.len()),
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(1);
        }
    }
}
