<p align="center">
  <img src="web/public/logo.svg" alt="agrotwin logo: a leaf, half of it drawn in pixels" width="110">
</p>

<h1 align="center">agrotwin</h1>

<p align="center">
  <b>Build digital twins of your fields on a map, run them on your own computer, and share them with everyone.</b><br>
  Satellites, drones, weather, soil and sensors in; NDVI, zones, prescriptions, crop models and
  alerts out. Every step is a box you can see, check, reuse, and publish to agrotwin cloud.
</p>

<p align="center">
  <img alt="Engine in Rust" src="https://img.shields.io/badge/engine-Rust-b84a2c?style=flat-square&logo=rust&logoColor=white">
  <img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-2563eb?style=flat-square">
  <img alt="78 example twins" src="https://img.shields.io/badge/examples-78-0e9384?style=flat-square">
  <img alt="Free cloud for flows" src="https://img.shields.io/badge/agrotwin%20cloud-free-7c3aed?style=flat-square">
</p>

<p align="center">
  <a href="#install"><img alt="Install in one command" src="https://img.shields.io/badge/Install-one%20command-0e9384?style=for-the-badge" height="36"></a>
  <a href="#share-and-reuse-flows-agrotwin-cloud"><img alt="Share flows on agrotwin cloud" src="https://img.shields.io/badge/Share-on%20agrotwin%20cloud-7c3aed?style=for-the-badge" height="36"></a>
  <a href="docs/README.md"><img alt="Read the docs" src="https://img.shields.io/badge/Read-the%20docs-2563eb?style=for-the-badge" height="36"></a>
</p>

<p align="center">
  <img src="docs/images/hero.webp" alt="The agrotwin editor in dark mode: the palette of sources on the left; at the top the twin's graph (two Sentinel-2 searches, NDVI before and after a hailstorm, the drop, the damaged patches), each box with its result; below, the NDVI drop over the field on a satellite map; on the right, the selected step's settings" width="100%">
</p>

<p align="center">
  <img src="docs/images/demo.webp" alt="The editor running a twin: the NDVI of a maize field from Sentinel-2, shown on the map image by image from the bare soil of May to the closed canopy of July, then its mean over the field as a curve in the Chart tab" width="800"><br>
  <sub>A maize field's NDVI from Sentinel-2, image by image from May to July, and its mean over the field (<code>examples/ndvi_mean_per_image.twin.yaml</code>).</sub>
</p>

**Try it** (macOS on Apple silicon or Linux; needs only [uv](https://docs.astral.sh/uv/getting-started/installation/)):

```sh
uv tool install agrotwin
agrotwin app
```

The editor opens in your browser. Pick an example and press **Run**. On Windows or an Intel
Mac, run it in Docker instead; see [Install](#install).

## Why agrotwin

- **Share in one click, reuse in one box.** Publish a twin to **agrotwin cloud**, a free hub
  for the community. Anyone can find it, rate it, comment on it and open it in their editor. A
  whole chain of steps can become a **flow**: a single box with its own settings that other
  twins drop in.
- **Safe to open.** A shared flow is plain text, never a program. Opening one runs nothing.
  Your keys and your farm's data never leave your computer, and Python inside a twin runs only
  in the operating system's sandbox.
- **No downloading, clipping or resampling by hand.** Draw a field and add a Sentinel-2 box. The
  images arrive clipped, cloud-free and on the field's grid. Station rain, five-day NDVI and
  15-minute probes line up by themselves.
- **One box, one job.** A source fetches, an index computes, a statistic summarises. Each box
  shows its result: a thumbnail, a number or a curve. Click it to see it on the map.
- **Checked before it runs.** Units, inputs and settings are checked as you build, and every
  error says what to write instead, before anything is downloaded.
- **From the map to the machine.** Send a prescription to the tractor (ISOXML, Shapefile, KML),
  answer HTTP requests, read MQTT sensors, write Modbus, or alert someone by email or Telegram.

## Share and reuse flows: agrotwin cloud

<p align="center">
  <img src="docs/images/hub.webp" alt="agrotwin cloud: the community's flows sorted by rating, each with its author, topic, stars and comments; topics and tags to filter by, and the latest comments on the left" width="100%">
</p>

**agrotwin cloud** is a free hub where the community shares its twins and flows, and it is built
into the editor. You don't need an account to browse and open public flows. Sign in with Google to:

- **Publish** your twins. They go up private, and one click on the lock makes them public.
- **Sync** them across computers. Each one is marked *only here*, *only in the cloud*, *in sync*
  or *changed*.
- **Rate and comment** on other people's flows, and **open** any of them in the editor as your
  own copy.
- **Go back** to any earlier version of a flow. Every save is kept, so nothing is lost.

A **flow** packs a chain of steps into one reusable box. You can always open it back up into its
steps. For example, the built-in tree counter is 9 steps on the aerial photo, and another twin
uses all of it in two lines:

```yaml
  - id: trees
    op: agrotwin/count_trees@1      # a flow: 9 steps, used as one
    inputs: [grove]
    params: { spacing: 10 }         # one of the settings the flow exposes
```

**Why it is safe to share:**

- **A flow is only text.** It is a `.twin.yaml` file that the engine checks like any other twin.
  It cannot carry a program, read your files or reach your keys. A flow declares the keys it
  needs; it never contains them.
- **Python runs in a sandbox.** Code inside a twin runs only in the operating system's sandbox,
  with no network, no file writes and no environment.
- **Your data stays local.** Twins always run on your own computer, and results never go to the
  cloud.
- **The database decides access.** Who can see or change what is enforced by the database
  itself (row-level security, tested).

`agrotwin cloud disable` turns the hub off and `agrotwin cloud enable` turns it on again.
[cloud/README.md](cloud/README.md) explains how to run your own, and
[docs/SHARING.md](docs/SHARING.md) covers the full design.

## A tour

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/trees.webp" alt="Counting olive trees on the PNOA aerial photo: a crown index, local maxima and their centroids, one yellow dot per tree over the grove" width="100%"><p align="center"><sub><b>Count trees.</b> The aerial photo's bands, a crown index and local peaks, with one dot per tree: 522 olives.</sub></p></td>
<td width="50%" valign="top"><img src="docs/images/prescription.webp" alt="Three management zones from k-means on the season's Sentinel-2 NDVI, over a durum wheat field" width="100%"><p align="center"><sub><b>Zones and prescriptions.</b> The season's NDVI split into three management zones, with a nitrogen rate for each, ready for the spreader.</sub></p></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="docs/images/chart.webp" alt="The Chart tab: the NDVI of a maize field image by image from May to July, its mean rising from 0.2 to 0.77 with the field's spread shaded" width="100%"><p align="center"><sub><b>Charts.</b> Any step over time: the field's mean and its spread, image by image. Click a day to see it on the map.</sub></p></td>
<td width="50%" valign="top"><img src="docs/images/three_d.webp" alt="The map in 3D: the Copernicus DEM around vineyards draped over the terrain, with the frost-pocket analysis in the graph above" width="100%"><p align="center"><sub><b>3D.</b> Any layer draped over the terrain, or drawn with its values as heights.</sub></p></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="docs/images/flood.webp" alt="Flood extent from Sentinel-1 radar: backscatter before and after in decibels, and the flooded pixels in yellow over the plain" width="100%"><p align="center"><sub><b>Radar.</b> Sentinel-1 before and after a storm, in decibels, shows what went under water, through cloud or not.</sub></p></td>
<td width="50%" valign="top"><img src="docs/images/docs.webp" alt="The Docs tab for the Clump op: what it does, when to use it, its inputs and settings, and example twins drawn as small sketches to open" width="100%"><p align="center"><sub><b>Docs in place.</b> Every op explains what it does and when to use it, with example twins you can open in one click.</sub></p></td>
</tr>
</table>

These come from the [78 example twins](examples/README.md), each run on a real parcel from a
public register. Open any of them from **Examples** in the editor.

## Features

| Area | Highlights |
|---|---|
| **Sharing** | agrotwin cloud: publish, sync, rate, comment and version twins and flows; flows reused as single boxes; links that open a twin |
| **Satellites** | Sentinel-2, Sentinel-1 RTC, Landsat, HLS, MODIS, ECOSTRESS; any spectral index; composites over a period; Google Earth Engine (plugin) |
| **Weather and soil** | Open-Meteo, NASA POWER, CHIRPS, SoilGrids; daily, hourly or any period, summed or averaged according to the variable |
| **Aerial and drone** | Spain's PNOA orthophotos and LiDAR; drone photos turned into reflectance, surface models and orthophotos (plugin) |
| **Terrain** | Copernicus DEM, slope, aspect, focal statistics, landforms; 32 WhiteboxTools ops for flow paths and hydrology (plugin) |
| **Analysis** | A raster calculator that checks units, zonal statistics, k-means zones, regions with their area, peaks, buffers and shapes (GEOS), automatic reprojection to the field's UTM zone |
| **Models** | FAO's AquaCrop, calibrated pixel by pixel to the canopy seen from space; EPANET pipe networks; ONNX models from HuggingFace |
| **Your code** | Python inside a twin, run in the OS sandbox; your own Python functions as boxes in the palette |
| **Outputs** | GeoJSON, cloud-optimised GeoTIFF, ISOXML task data, Shapefile and KML prescriptions, Modbus |
| **Live** | `agrotwin run` serves a twin: HTTP endpoints for any plot, webhook and MQTT readings, schedules, triggers and alerts (email, MQTT, HTTP, Telegram) |
| **Editor** | 2D and 3D maps, charts, scenarios, notes on every box, op docs with examples, a built-in console for a coding assistant, dark mode |

## Install

One command, with nothing else to install first: no Rust, no GDAL. With
[uv](https://docs.astral.sh/uv/getting-started/installation/):

```sh
uv tool install agrotwin
agrotwin app
```

(or `pipx install agrotwin`). The editor opens in your browser at http://127.0.0.1:8765, on your
folder `~/agrotwin`, which holds your twins, flows and functions. Pick an example and press
**Run**. To update: `uv tool upgrade agrotwin`.

The package carries the engine, the editor, GDAL, PROJ and GEOS, for macOS 15+ on Apple silicon
and Linux (x86_64 and arm64, glibc 2.39+: Ubuntu 24.04, Debian 13, Fedora 40 and later), with
Python 3.12 or newer.

<details>
<summary><b>Windows, an Intel Mac or an older Linux: Docker</b></summary>

With [Docker Desktop](https://www.docker.com/products/docker-desktop/) (or Docker Engine on
Linux) running:

```sh
docker run --rm -p 8766:8766 -v "$PWD:/twin" -e AGROTWIN_TOKEN=change-me ghcr.io/pacs27/agrotwin
```

runs the `field.twin.yaml` of the current folder as a service. For the editor, the installer
builds the image and puts an `agrotwin` command on your path:

```sh
git clone https://github.com/pacs27/agrotwin.git && cd agrotwin && ./install.sh   # install.cmd on Windows
agrotwin
```

The first build takes a while because it compiles the engine.

</details>

<details>
<summary><b>From source</b></summary>

Needs [`just`](https://github.com/casey/just), [`uv`](https://docs.astral.sh/uv/), `pnpm`, a
Rust toolchain, CMake and GDAL (`brew install gdal` or `apt install libgdal-dev libclang-dev`).

```sh
just wheel                               # dist/agrotwin-*.whl, with GDAL, PROJ and GEOS inside
uv tool install dist/agrotwin-*.whl
agrotwin app                             # the editor on ~/agrotwin
```

To work on agrotwin itself, `just editor` serves the editor with live rebuilds and `just check`
runs every check. See [CONTRIBUTING.md](CONTRIBUTING.md).

</details>

## Quick start

Run `agrotwin`, pick an example and press **Run**. You can also write a twin by hand. This one
gives the NDVI of a maize field, image by image, and its mean over the field:

```yaml
# field.twin.yaml
ir: agrotwin/1
nodes:
  - id: plot
    op: core/shape@1
    params: { geometry: { type: Polygon, coordinates: [[[-0.2397, 41.8217], [-0.2365, 41.8243], [-0.2378, 41.8268], [-0.2404, 41.8267], [-0.2431, 41.8243], [-0.2397, 41.8217]]] } }
  - id: bands
    op: sentinel2/l2a@2
    inputs: [plot]
    params: { start: 2026-05-15, end: 2026-07-15, cloud_max: 20 }
  - id: ndvi
    op: core/spectral_index@1
    inputs: [bands.nir, bands.red]
    params: { index: ndvi }
  - id: mean_ndvi
    op: core/zonal_stats@1
    inputs: [ndvi, plot]
    params: { stat: mean }
```

```sh
agrotwin check field.twin.yaml          # what each step gives (units, grid, dates), or the error and its fix
agrotwin app                            # open it in the editor
agrotwin run field.twin.yaml            # serve it: its endpoints, its triggers, its live inputs
agrotwin ops                            # every op, by source and sector
agrotwin ops sentinel2/l2a@2            # one op in full: inputs, settings, outputs
```

New to the editor? Follow the [tutorial](docs/TUTORIAL.md): eight short chapters with screenshots, key concepts, recipes, every step and how to write plugins. The [full quick start](docs/QUICKSTART.md) walks through installing, a first twin, checking, running and sharing.

## How it works

A twin is a graph of single-purpose steps (the **Twin IR**, saved as `.twin.yaml`). A single
engine written in Rust reads the graph, checks it, plans it and runs it tile by tile on every
core, caching each result by its content. GDAL, PROJ and GEOS do the geospatial work. The editor
(React and MapLibre), the command line and the Python binding are thin layers over that engine.
Plugins (native Rust, Python, WASM or remote) add ops without changing it.

```
 satellites ─┐                                       ┌─ map, chart, 3D
 drones     ─┤    Twin IR    →    engine (Rust)    → ├─ GeoJSON, COG, ISOXML, SHP/KML
 sensors    ─┤  (.twin.yaml)      check · plan ·     ├─ HTTP endpoints, MQTT, Modbus
 models     ─┘        ↕           run · cache        └─ alerts: email, Telegram
               agrotwin cloud
```

| Read more | |
|---|---|
| [docs/TUTORIAL.md](docs/TUTORIAL.md) | Eight chapters with screenshots: the editor, concepts, recipes, every step, plugins |
| [docs/QUICKSTART.md](docs/QUICKSTART.md) | Install, first twin, check, run, share |
| [docs/DESIGN.md](docs/DESIGN.md) | The full design: variables, layers, domains, connectors, models, the twin |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | The engine: Twin IR, planner, cache, plugins |
| [docs/SHARING.md](docs/SHARING.md) | Sharing flows and models, and how it stays safe |
| [docs/ops/](docs/ops/README.md) | Every op, with a worked example |
| [examples/](examples/README.md) | 78 example twins on real parcels |
| [plugins/](plugins/README.md) | AquaCrop, EPANET, drone, Earth Engine, Whitebox; writing your own |
| [docs/ROADMAP.md](docs/ROADMAP.md) | What comes next |

## License

[Apache License 2.0](LICENSE). Third-party notices are in [THIRD_PARTY.md](THIRD_PARTY.md). To
cite agrotwin, see [CITATION.cff](CITATION.cff).
