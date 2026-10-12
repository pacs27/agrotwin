# drone

A drone flight's photographs, RGB or multispectral, into maps. One node per step:

```
drone/images@1 → drone/reflectance@1 → drone/align@1 → drone/surface@1
                   (multispectral)                    → drone/orthophoto@1 (one band each)
```

The orthophotos are rasters like any other: indices (`core/spectral_index@1`), zones, statistics
per plot. `examples/ndvi.twin.yaml` makes the NDVI of a DJI Mavic 3M flight.

| Op | What it does |
|----|--------------|
| `drone/images@1` | Reads a folder of photographs (DJI XMP, EXIF GPS): a point per capture, the photographs inside. |
| `drone/reflectance@1` | Levels into reflectance: black level, gain, exposure, vignetting, sunlight sensor (DJI's formulas). |
| `drone/align@1` | Structure from motion with COLMAP (cameras, lens, sparse points), placed by GPS; other bands lined up by a homography (ECC). |
| `drone/surface@1` | The surface's height from the aligned points. |
| `drone/orthophoto@1` | One band as an orthophoto over a height model (or the mean ground), as reflectance when asked. |

## What runs where

- The alignment is `python/align.py`, run with `AGROTWIN_PYTHON` (the binding's interpreter) or
  `python3`, and needs **pycolmap** (`uv pip install pycolmap`, or `pip install 'agrotwin[drone]'`).
  It runs the first time a map needs it and is kept in `~/.cache/agrotwin/drone`
  (`AGROTWIN_DRONE_CACHE`), keyed by the photographs (names, sizes, times) and the settings.
- Metadata, reflectance, the surface and the orthophotos are this crate's Rust; photographs are
  read through GDAL.

## Resources

Aligning hundreds of large photographs is the heaviest thing a twin does. It works within what the
user's **Resources** give a run (the editor's top bar, or `~/agrotwin/resources.yaml`; half the
cores and half the memory by default; `AGROTWIN_THREADS` / `AGROTWIN_MEMORY` for one program):

- COLMAP finds features on images of at most 3200 pixels a side, on as many threads as fit in the
  memory, and matches and maps on the threads given.
- The copies it reads are written by as many threads as fit in the memory; the orthophotos keep a
  quarter of it in photographs.
- The alignment runs at a lower priority (`nice`), and is stopped with an error saying to raise
  the memory if it goes past it: macOS has no hard limit to put on a process, so it is watched.

## Code and licences

Everything here is this project's code (Apache-2.0). It calls, never copies:

- [COLMAP / pycolmap](https://colmap.github.io/) (BSD-3-Clause) for feature extraction, matching
  and bundle adjustment, as a Python dependency.
- GDAL (MIT) for reading the photographs.

The radiometric formulas follow DJI's public image processing guides (Mavic 3M, P4 Multispectral);
band alignment is the ECC method (Evangelidis and Psarakis, 2008), written here from the paper.
No code of OpenDroneMap, OpenSfM's ODM parts or OpenMVS (AGPL-3.0) is used.

## Tests

`cargo test -p agrotwin-drone` writes synthetic flights (a textured field photographed by a
two-band head, DJI-style TIFFs with XMP) and checks the set, the orthophotos (green, near infrared
through the homography, reflectance) and a DEM in another CRS and datum. `just drone` also aligns
a synthetic flight with COLMAP (needs pycolmap for `AGROTWIN_PYTHON`).
