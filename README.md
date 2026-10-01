# agrotwin

Agronomic digital twins built on **layers**: data with a variable, units, spatial and temporal resolution and resampling rules, combined through formulas, rules and AI models, and exported to any format (GeoJSON, ISOXML, Modbus, API…).

> **Everything is a variable, at a place and a time.**
> You ask for variables; the system works out how to get, align and compute them.

Supporting documents:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the engine, language-independent (Twin IR + Rust + plugins).
- [docs/ROADMAP.md](docs/ROADMAP.md): the implementation phases.
- [docs/EXAMPLES.md](docs/EXAMPLES.md): step-by-step examples with the Python API.
- [docs/SHARING.md](docs/SHARING.md): sharing flows and models on HuggingFace, serverless and running locally.

This document explains **how it would be done**, top to bottom:

1. [The simple API](#1-the-simple-api)
2. [The concepts](#2-the-concepts)
3. [Variables: the common language](#3-variables-the-common-language)
   - [3.1 We don't invent variables: an index over standards](#31-we-dont-invent-variables-an-index-over-standards)
4. [Layers](#4-layers)
   - [4.5 Domains: where values live](#45-domains-where-values-live)
5. [Connectors: how layers are born](#5-connectors-how-layers-are-born)
6. [Rules and functions](#6-rules-and-functions)
7. [HuggingFace-style models](#7-huggingface-style-models)
8. [Outputs and triggers](#8-outputs-and-triggers)
9. [The Twin](#9-the-gemelodigital)
10. [Agents](#10-agents)
11. [Complete examples](#11-complete-examples)
12. [Internal architecture](#12-internal-architecture)
13. [Tech stack and languages](#13-technology-stack-and-languages)
14. [Package structure](#14-package-structure)
15. [Roadmap](#15-roadmap)
16. [What already exists and how this differs](#16-what-already-exists-and-how-it-differs)

---

## 1. The simple API

This is all a user needs to know to get started:

```python
from agrotwin import Twin, model

tw = Twin("North Grove", area="farm.geojson", period="2026", crop="olive")

tw.connect("aemet")
tw.connect("sentinel2")
tw.connect("finquet")

# Formulas with layers, as if they were numbers
tw.kc      = 1.44 * tw.sentinel2.ndvi - 0.1
tw.etc     = tw.kc * tw.aemet.et0
tw.balance = tw.finquet.soil_moisture.to("mm", depth="60cm") - tw.etc + tw.aemet.rain

# AI models, as if they were functions
tw.pred = model("hf://paco/water-net")(tw.finquet.soil_moisture, tw.aemet.et0, tw.sentinel2.ndvi)

# Outputs
tw.balance.per_zone("parcel").save("balance.geojson")
tw.balance.today().per_zone("sector").output("modbus", "192.168.1.50:4001")
```

What you did **not** have to do:

- Download scenes, clip them to the boundary or filter clouds.
- Turn the ET0 of a station (a point) into a 10 m grid.
- Interpolate NDVI (every ~5 days) to daily.
- Average the probes (every 15 min) to daily.
- Convert volumetric moisture (m³/m³) to depth (mm).
- Split the computation into chunks and parallelize it.

The system decides all of that from **the variable** of each layer.

---

## 2. The concepts

There are only five, and in day-to-day use two matter (the twin and the layers):

| Concept | What it is | Example |
|---|---|---|
| **Variable** | The *what*: canonical name, units and how it behaves when the scale changes | `ndvi`, `et0`, `rain`, `plants`, `om` |
| **Layer** | A variable over a **domain** (grid, points, polygons, network…), with frequency, value range and recipe. **It is the only thing that flows through the system.** | `tw.sentinel2.ndvi` |
| **Recipe** | Where a layer comes from: **connector**, **rule** or **model** | `aemet`, `kc * et0`, `water-net` |
| **Output** | Where it goes: file, protocol, API | `geojson`, `modbus`, `isoxml` |
| **Twin** | The container: where, when, sources, named layers, outputs and state | `Twin("North Grove", …)` |

```
Twin          where + when + sources + named layers + outputs + state
 ├── connect(...)      connectors → make layers          (tw.aemet.et0)
 ├── tw.x = formula    rules      → derived layers       (tw.etc)
 ├── tw.x = model(…)   AI         → derived layers       (tw.plants)
 └── .output / .on     outputs    → geojson, csv, modbus, isoxml, api

Layer                  variable + domain + time + units + values + resampling + recipe
```

A source is a recipe with no inputs, an output is a recipe with no output, and an AI model is a recipe like any other. That is why **any piece fits with any other piece**.

---

## 3. Variables: the common language

The key to the design is that **resampling and aggregation rules live in the variable**, not in the code of each node. That way, any layer can be combined with any other without anyone thinking about resolutions.

**agrotwin does not invent variables.** Each variable is a short alias (the one written in formulas) that points to an identifier from an existing standard (see [3.1](#31-we-dont-invent-variables-an-index-over-standards)):

```python
from agrotwin import Variable

Variable("ndvi",          id="cf:normalized_difference_vegetation_index",     units="1",       values=(-1, 1),   space="intensive",   time="interpolate")
Variable("et0",           id="cf:water_potential_evapotranspiration_amount",  units="mm/d",    values=(0, 20),   space="intensive",   time="sum")
Variable("rain",          id="cf:lwe_thickness_of_precipitation_amount",      units="mm",      values=(0, 500),  space="intensive",   time="sum")
Variable("soil_moisture", id="cf:volume_fraction_of_condensed_water_in_soil", units="m3/m3",   values=(0, 0.6),  space="intensive",   time="mean")
Variable("plants",        id="agrotwin:plants",                               units="{count}",                   space="extensive",   time="static")
Variable("soil_class",    id="agrotwin:soil_class", classes=["clay", "loam", "sandy"],                           space="categorical", time="static")
Variable("om",            id="agrotwin:om",                                   units="%",       values=(0, 15),   space="intensive",   time="static")
```

What each behavior means:

| `space` | When reducing resolution (aggregating) | When increasing resolution | Examples |
|---|---|---|---|
| `intensive` | area-weighted mean | bilinear | NDVI, temperature, moisture, OM |
| `extensive` | sum | area-proportional split | number of plants, kg harvested |
| `categorical` | mode | nearest | soil type, management zone |

| `time` | When aggregating (daily → weekly) | When disaggregating / filling gaps | Examples |
|---|---|---|---|
| `interpolate` | mean | linear interpolation between observations | NDVI, LAI |
| `sum` | sum | uniform split | rain, ET0, irrigation |
| `mean` | mean | repeat the last value | moisture, temperature |
| `static` | — | constant value | soil, plants, OM |

**Units**: each variable carries UCUM units, resolved by the engine (not `pint`, so it behaves the same from any language). The system automatically converts what is compatible (`mm` ↔ `m³/ha`, `kg/ha` ↔ `t/ha`) and **rejects** what makes no physical sense (see [errors](#103-errors-that-say-how-to-fix-themselves)).

`space` and `time` are readable shortcuts for the **CF `cell_methods`**, which is how the standard describes the aggregation of a variable: `intensive` → `area: mean`, `extensive` → `area: sum`, `categorical` → `area: mode`; `sum` → `time: sum`, `mean` → `time: mean`, `interpolate` → `time: point` (instantaneous observations). The catalog stores the `cell_methods` and the shortcuts are derived from them. The only thing specific to us is the rule for **increasing** resolution (bilinear, proportional split, nearest…), which CF does not define.

The variable catalog is **shared**: a versioned `catalog/variables.yaml`, along the lines of Finquet's `canonical-variables.json`. Connectors, models, the visual editor and agents all use the same aliases.

### 3.1 We don't invent variables: an index over standards

No standard covers everything, but combining a few leaves very little to invent. The agrotwin catalog is **an index**: short alias → standard identifier + units + `cell_methods`. It is the same pattern used by Google Data Commons (stable ids over schema.org) or `cf-xarray` (aliases over CF).

| Need | Standard used | Examples |
|---|---|---|
| Climate, physical soil, ET, vegetation indices | [**CF Standard Names**](https://cfconventions.org/Data/cf-standard-names/current/build/cf-standard-name-table.html) (v95, ~5,100 names) | `air_temperature`, `relative_humidity`, `dew_point_temperature`, `wind_speed`, `wind_from_direction`, `soil_temperature`, `canopy_temperature`, `surface_downwelling_shortwave_flux_in_air`, `volume_fraction_of_condensed_water_in_soil`, `normalized_difference_vegetation_index`, `leaf_area_index`, `water_evapotranspiration_amount`, `soil_mass_content_of_inorganic_nitrogen_expressed_as_nitrogen` |
| How each variable is aggregated | **CF `cell_methods`** | `time: sum`, `area: mean` |
| Satellite and drone bands | **STAC** `bands` / `eo:common_name` | `red`, `nir`, `rededge`, `swir16` |
| Machinery rates, flows and states | **ISOBUS DDI** (the ISOXML dictionary) | prescribed and applied rate per area |
| Crops, pests, diseases | **EPPO** | `OLVEU` (olive) |
| Agronomic concepts with no physical quantity | **AGROVOC** | soil types, practices |
| Units | **UCUM** (and its **UN/CEFACT** equivalent for NGSI-LD) | `mm`, `m3/m3`, `kg/ha`, `{count}` |
| Model card | **STAC MLM** (Machine Learning Model) | see [7.1](#71-the-model-card) |

What is **not in CF** (checked against v95): soil organic matter, soil electrical conductivity, leaf wetness, matric tension, harvest yield and number of plants. For those, the search order is the **ICASA/AgMIP** variable dictionary (crop models) and then **AGROVOC**. Only what is in neither gets its own id with the `agrotwin:` prefix, and is documented as such.

A catalog entry:

```yaml
# catalog/variables.yaml
version: 1.0.0

soil_moisture:                                         # alias: what is written in formulas
  id: cf:volume_fraction_of_condensed_water_in_soil    # canonical identifier
  match: exact                                         # exact | close | broad (SKOS)
  units: m3/m3                                         # UCUM
  values: [0, 0.6]
  cell_methods: { area: mean, time: mean }
  upsample: { space: bilinear, time: ffill }           # the only thing specific to us
  dims: [depth]
  aliases: [soil_moisture]                             # names in other systems (Finquet)

et0:
  id: cf:water_potential_evapotranspiration_amount
  match: broad                                         # FAO-56 ET0 is a specific potential ET (reference crop)
  units: mm/d
  cell_methods: { area: mean, time: sum }

plants:
  id: agrotwin:plants                                  # does not exist in any standard
  units: "{count}"
  cell_methods: { area: sum }
```

Catalog rules:

1. **The canonical id is the standard's.** The alias is just a convenience: `tw.sentinel2.ndvi` and `normalized_difference_vegetation_index` are the same variable.
2. **The equivalence type is declared** (`match`, as in SKOS): `exact` if it is the same quantity, `close` or `broad` if it is similar. A model that asks for `exact` does not accept a `broad` one without warning.
3. **Units are stored in UCUM**, even if CF uses its canonical units (K, kg m-2, m). Conversion is automatic: `rain` in mm ↔ `lwe_thickness_of_precipitation_amount` in m.
4. **Aliases are never renamed.** If an alias changes meaning, it is marked `deprecated` and another one is created. The catalog follows semver and models declare which version they were trained against.
5. **Finquet aliases are respected**: many already match CF (`air_temperature`, `relative_humidity`, `soil_temperature`, `canopy_temperature`, `wind_speed`). Unit differences (Finquet stores `soil_moisture` in %) are handled by unit conversion.
6. **Crops are EPPO codes.** `crop="olive"` is an alias that resolves to `OLVEU`.

### 3.2 How it goes out

The index is what allows talking to other systems without translating by hand:

| Destination | What it receives |
|---|---|
| NetCDF / Zarr / COG | CF attributes: `standard_name`, `units`, `cell_methods` |
| STAC | `bands` with `common_name`; the model card as STAC MLM |
| NGSI-LD (FIWARE) | entities from [Smart Data Models AgriFood](https://smartdatamodels.org/) (`AgriParcel`, `AgriSoil`…) with `unitCode` UN/CEFACT; the JSON-LD `@context` is **generated** from the catalog, not written by hand |
| ISOXML | ISOBUS DDI in prescriptions and applied data |

NGSI-LD and ISOXML live **at the edges**, as connectors and outputs. They do not define the internal model: NGSI-LD is not designed for rasters or multi-resolution cubes (see [§16](#16-what-already-exists-and-how-it-differs)).

---

## 4. Layers

### 4.1 What a layer is

```python
class Layer:
    variable: Variable              # what it is
    units: str                      # may differ from the variable's (converted)
    values: Range | Classes         # valid range, nodata or classes
    domain: Domain                  # where the values live: Grid(10m), Points, Polygons, Network… (§4.5)
    dims: dict                      # extra dimensions: depth, band, member…
    freq: str                       # "5D", "1D", "15min", "static"
    crs: str                        # "EPSG:32630"
    resample: Resample              # the variable's by default; can be overridden
    recipe: Recipe                  # Connector | Rule | Model

    # API
    def load(self, where=None, when=None) -> Data      # executes (lazy up to here)
    def configure(self, **kw) -> "Layer"               # copy with a different configuration
    def to(self, units, **kw) -> "Layer"               # unit conversion
    def per_zone(self, zones, stat=None) -> "Layer"    # aggregate over zones (parcel, sector…)
    def per_cell(self, res, stat=None) -> "Layer"      # aggregate to a coarser grid
    def per_time(self, period, stat=None) -> "Layer"   # aggregate over time (day, week, season…)
    def over_depth(self, range, stat=None) -> "Layer"  # integrate a profile
    def select(self, **dim) -> "Layer"                 # pick a member / quantile (no aggregation)
    def on(self, domain) -> "Layer"                    # domain change (raster → network, network → raster…)
    def save(self, path, **kw)                         # write a file; the format comes from the extension
    def output(self, fmt, uri, **kw)                   # any other destination (modbus, http, isoxml…)
    def plan(self) -> Plan                             # what would be downloaded and computed, and the cost
    def explain(self) -> Tree                          # how it is computed
    def describe(self) -> dict                         # metadata as JSON
```

```python
>>> tw.sentinel2.ndvi
Layer(ndvi · 1 · [-1, 1] · 10m · ~5D · EPSG:32630 · resample=bilinear/interpolate · src=sentinel2)
```

### 4.2 Layers are lazy and have operators

`tw.kc * tw.aemet.et0` **computes nothing**: it creates a new layer that remembers the operation and its inputs. It only runs on `.load()`, `.save()`, `.output()` or `.plot()`.

```python
etc = tw.kc * tw.aemet.et0            # Layer(etc · mm/d · 10m · 1D · src=rule)
deficit = (etc - tw.aemet.rain).clip(min=0)
stress = (tw.balance < 0.5 * tw.soil.taw).where(1, 0)
```

When two different layers are combined, the alignment rules apply:

- **Spatial resolution**: the finest of the inputs, unless the context or the output asks for another.
- **Temporal frequency**: the finest, with each variable's `time` rules.
- **CRS**: that of the first raster layer, or the farm's local UTM.

### 4.3 Configuring a layer

```python
ndvi    = tw.sentinel2.ndvi(cloud_max=20)                    # connector options
ndvi_20 = ndvi.configure(res="20m", resample="average")      # same layer, another scale
ndvi_w  = ndvi.per_time("week")                               # aggregated to weeks
ndvi_p  = ndvi.per_zone("parcel")                            # mean per parcel (intensive)
```

Each verb names the dimension it aggregates, so a line says what is lost: `per_zone` (space → zones), `per_cell` (finer grid → coarser grid), `per_time` (time → periods), `over_depth` (a profile → one value). The statistic comes from the variable's `cell_methods` (rain sums, NDVI averages) unless you pass `stat=`. In the graph each one is an explicit node, `core/aggregate@1` with `{dim, to, stat}`, and the `stat` is written even when the catalog chose it, so `explain()` shows it.

### 4.4 Seeing how it is computed

```python
>>> tw.etc.explain()
etc  [10m · 1D · mm/d]
 └─ multiply
     ├─ kc  ← rule "1.44 * ndvi - 0.1"
     │    └─ ndvi ← sentinel2         [10m · ~5D]   ⟶ interpolate to 1D
     └─ et0 ← aemet:5402 (Córdoba)    [point · 1D]  ⟶ broadcast to 10m grid
```

### 4.5 Domains: where values live

A layer is **a variable over a domain**. The domain says *where* the values live: in pixels, in points, in polygons, in the nodes of a network… Everything else (formulas, outputs, `explain()`, agents) works the same whatever the domain.

```
Layer = variable × domain × time (× extra dimensions)
```

#### Domain types

| Domain | Where the values live | Example layers |
|---|---|---|
| `Grid` | pixels of a regular grid (or hexagonal, H3) | NDVI, ETc, OM, elevation, interpolated yield map |
| `Points` | points with their own identity | sensors, soil analyses, individual trees, yield monitor |
| `Lines` | lines without topology | crop rows, field boundaries, machinery passes |
| `Polygons` | zones | parcels, irrigation sectors, management zones, SIGPAC enclosures |
| `Network` | **nodes and edges** of a graph with geometry and topology | pressure at nodes, flow in pipes, diameter, roughness |
| `Tracks` | points that move over time | tractor (actual applied rate), drone, GPS-tracked livestock |
| `PointCloud` | 3D point cloud | LiDAR or photogrammetry: canopy height and volume |
| `Scalar` | a single value for the whole farm | electricity tariff per period, irrigation community allotment, price |

`Points` with their own identity enable **plant-level twins**: each tree is a point with its history (vigor, harvest, treatments, photos).

#### Extra dimensions

Some variables need another dimension besides space and time. They are not domains, but additional axes of the layer:

| Dimension | What for | Example |
|---|---|---|
| `depth` | vertical profile | soil moisture at 10, 30 and 60 cm |
| `band` | spectrum | Sentinel-2 or hyperspectral bands |
| `member` / `quantile` | uncertainty | weather forecast by ensemble members, p10/p50/p90 of a model |

```python
tw.finquet.soil_moisture
# Layer(soil_moisture · m3/m3 · Points(4 probes) · dims={depth: [10, 30, 60] cm} · 15min)

tw.finquet.soil_moisture.over_depth("0-60cm")      # integrates the profile (per the variable's rules)
tw.aemet.rain_forecast.select(member="p90")          # pessimistic forecast scenario
```

#### The network as a domain

A network is geospatial (each node has coordinates and each edge is a line), but it also has **topology**: what is connected to what and in which direction the water flows.

```python
from agrotwin import Network

network = tw.generate("drip_network", hydrant=(345120, 4189300),
                  lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
# or: network = Network.from_inp("farm.inp")

network
# Network(1,240 nodes · 1,236 edges · 12 sectors · EPSG:25830)

network.nodes      # id, type (hydrant|valve|emitter|junction), geometry (point), area (m² it irrigates)
network.edges      # id, from, to, type (pipe|valve|pump), geometry (line)
network.sectors    # Polygons: area irrigated by each sector
```

The network's attributes are layers over nodes or over edges:

```python
network.elevation      # Layer(elevation · m   · Network.nodes · static)
network.diameter       # Layer(diameter  · mm  · Network.edges · static)
network.roughness      # Layer(roughness · 1   · Network.edges · static)
network.emitter_q      # Layer(emitter_q · l/h · Network.nodes[emitter] · static)
```

And operations that only exist on a graph:

```python
network.upstream("V-03")              # everything that feeds valve V-03
network.downstream("H-01")            # everything hanging from the hydrant
network.path("H-01", "E-0841")        # path from the hydrant to an emitter
tw.pressure.along(network.path("H-01", "E-0841")).plot()   # pressure profile
```

#### Changing domain: `.on()`

Going from one domain to another is **just another adapter**, like resampling from 30 m to 10 m, and it follows **the same variable rules** (`intensive`, `extensive`, `categorical`):

| From → to | Rule | Example |
|---|---|---|
| Grid → Points / Network.nodes | `intensive`: sample at the point | DEM elevation at each emitter |
| Grid → Network.nodes | `extensive`: sum over the **area each node irrigates** | ETc (mm × m²) → liters per emitter |
| Grid → Polygons | `intensive`: weighted mean · `extensive`: sum | mean NDVI per parcel |
| Points → Network.nodes | snap to the nearest node | pressure sensor → network node |
| Network.nodes → Grid | spread over its area | water applied per emitter → mm per pixel |
| Network → Polygons | aggregate per sector | minimum pressure per sector |
| Tracks → Grid | rasterize with the working width | actual rate applied by the fertilizer spreader |
| PointCloud → Grid | per-cell statistic | maximum canopy height at 0.5 m |
| Scalar → any | broadcast | same electricity tariff across the whole farm |

```python
tw.network.elevation = tw.dem.elevation.on(tw.network.nodes)      # sampling
tw.demand = tw.etc.on(tw.network.nodes)                      # sum over irrigated area (mm → l)
tw.actual_irrigation = sim.emitter_flow.on(tw.grid)              # spread over each emitter's area
tw.actual_dose = tw.tractor.rate.on(tw.grid, width="24m")  # as-applied
```

The **area associated with each element** (the m² an emitter irrigates, a sector's polygon or a machine's working width) is what makes it possible to move between domains without glue code.

---

## 5. Connectors: how layers are born

A **connector** is configured once and **makes layers**. Each one declares the environment variable it reads its key from (`AEMET_KEY`, `CDSE_KEY`…), so `tw.connect("aemet")` is enough; pass `api_key=` only to override it.

### 5.1 Using a connector

```python
s1 = tw.connect("sentinel1")

s1.layers()
# ['vv', 'vh', 'vv_vh_ratio', 'incidence_angle']

vv = s1.vv(orbit="descending", speckle_filter="lee")
# Layer(vv · dB · [-30, 5] · 10m · 6D · src=sentinel1)

s1.describe()     # options with their JSON Schema (for the web and agents)
```

Connector examples:

| Connector | Layers | Type |
|---|---|---|
| `sentinel2` | `ndvi`, `ndwi`, `ndre`, `bands(...)`, `scl` | raster, ~5D |
| `sentinel1` | `vv`, `vh`, `vv_vh_ratio` | raster, 6D |
| `aemet`, `siar` | `et0`, `rain`, `tmax`, `tmin`, `rh`, `wind` | point, 1D |
| `finquet` | `soil_moisture`, `irrigation`, sensors by canonical variable | point, 15min |
| `dem` | `elevation`, `slope`, `aspect`, `twi` | raster, static |
| `file` | whatever the file says (`.tif`, `.shp`, `.csv`, `.geojson`) | any |
| `yield_monitor` | `yield`, `moisture` | points, static |
| `lab` | `om`, `p_olsen`, `k`, `ph`, `n_min`… | points, static |

### 5.2 Creating a connector

You only have to declare **which layers it offers** and **how one is downloaded**. Clipping, caching, aligning and parallelizing are provided by the framework.

```python
from agrotwin import Connector, connector, spec, ApiKey, Option

@connector("sentinel1")
class Sentinel1(Connector):
    auth = ApiKey(env="CDSE_KEY")

    provides = {
        "vv": spec(variable="sar_vv", units="dB", values=(-30, 5), res="10m", freq="6D"),
        "vh": spec(variable="sar_vh", units="dB", values=(-35, 0), res="10m", freq="6D"),
    }

    options = {
        "orbit": Option(["ascending", "descending", "both"], default="both"),
        "speckle_filter": Option([None, "lee", "refined_lee"], default=None),
    }

    def search(self, where, when, **opts) -> list[Item]:
        """Which scenes exist (STAC). Lets the planner estimate cost."""
        return stac_search("sentinel-1-grd", bbox=where.bbox, datetime=when, **opts)

    def fetch(self, layer, item, window, **opts) -> Data:
        """Downloads ONLY the requested window of ONE scene (partial COG read)."""
        arr = read_cog(item.assets[layer], window=window)
        return speckle(arr, opts["speckle_filter"])
```

What matters in the contract:

- `search` returns **what exists** without downloading anything, and `plan()` uses it.
- `fetch` receives a **window** (one tile and one date), not "the whole farm". That way the framework parallelizes and caches per tile.
- A point connector (AEMET, sensors) implements the same thing, but returns a table with geometry.

A connector from a file is created with no code:

```python
tw.read("flight_2026-09.tif", name="drone", variable="rgb")
tw.read("lab.csv", x="lon", y="lat", crs=4326,
           columns={"MO": "om", "P": "p_olsen", "K": "k"})      # mapping to canonical variables
```

---

## 6. Rules and functions

There are three ways to create a derived layer, from least to most freedom.

### 6.1 Operators (the simplest)

```python
tw.kc  = 1.44 * tw.sentinel2.ndvi - 0.1
tw.etc = tw.kc * tw.aemet.et0
```

### 6.2 Rules as text (for the web and agents)

```python
tw.define("kc",  "1.44 * ndvi - 0.1")
tw.define("etc", "kc * et0")
tw.define("stress", "where(balance < 0.5 * taw, 1, 0)")

# Lookup tables
tw.define_lookup("kc_fenologico", key="phenology",
                 table={"budbreak": 0.50, "flowering": 0.65, "veraison": 0.55, "dormancy": 0.40})
```

The text is parsed into a tree (no `eval`), validated against the twin's variables and stored the same way as a formula written in Python.

### 6.3 Python functions (total freedom)

Any function becomes a node with `@layerfn`. The annotations **are variables**; with that the system knows how to wire it up and align its inputs.

```python
from agrotwin import layerfn, v
import numpy as np

@layerfn
def kc_olivo(ndvi: v.ndvi, fcover: v.fcover) -> v.kc:
    return np.clip(1.44 * ndvi - 0.1, 0.2, 0.9) * fcover
```

Inside the function you receive arrays (`xarray.DataArray`) **already aligned** to the same grid and dates, and you can use numpy, scipy, xarray or whatever you want.

Each function declares **what kind it is**, so the planner knows how to parallelize it ([§12.3](#123-node-types-and-how-they-are-parallelized)):

```python
@layerfn(kind="pointwise")                 # default: each pixel is independent
def kc_olivo(ndvi: v.ndvi) -> v.kc: ...

@layerfn(kind="focal", halo=1)             # needs neighbors (1 pixel around)
def slope(dem: v.elevation) -> v.slope: ...

@layerfn(kind="temporal")                  # needs the full series of each pixel
def water_balance(etc: v.etc, rain: v.rain, irrigation: v.irrigation, taw: v.taw) -> v.depletion:
    dr = np.zeros_like(etc)
    for t in range(1, etc.sizes["time"]):
        dr[t] = np.clip(dr[t-1] + etc[t] - rain[t] - irrigation[t], 0, taw)
    return dr

@layerfn(kind="zonal")                     # aggregates by zones (map-reduce)
def p90_by_zone(x: v.any, zones: v.zone) -> v.any: ...

@layerfn(kind="global")                    # needs to see everything (kriging, k-means)
def management_zones(*layers, n: int = 3) -> v.zone: ...
```

If you want to control the alignment yourself:

```python
@layerfn(grid="native", freq="native")     # I receive each input as it comes
def fusion_propia(ndvi: v.ndvi, lst: v.lst) -> v.eta: ...
```

---

## 7. HuggingFace-style models

### 7.1 The model card

Each model carries a `twin-model.yaml` next to its weights (on the HuggingFace Hub or locally). The card speaks **the same variable language**, and that allows it to be adapted automatically.

**It is not a proprietary format**: it is a STAC item with the [**STAC MLM**](https://github.com/stac-extensions/mlm) extension (Machine Learning Model, v1.6), written in YAML for convenience. `push()` also publishes it as `model.stac.json`, so any STAC catalog (Planetary Computer, Earth Engine, your own pgSTAC) can index and search it. What MLM does not cover goes in fields with the `agrotwin:` prefix.

```yaml
stac_extensions: [https://stac-extensions.github.io/mlm/v1.6.0/schema.json]
id: paco/olive-tree-detector

properties:
  mlm:name: olive-tree-detector
  mlm:architecture: YOLOv8
  mlm:tasks: [object-detection]           # MLM vocabulary: regression, classification,
                                          # segmentation, object-detection, downscaling…
  mlm:framework: onnxruntime

  mlm:input:
    - name: image
      bands: [red, green, blue]           # STAC common names
      input: { shape: [-1, 3, 1024, 1024], dim_order: [batch, bands, height, width], data_type: float32 }
      value_scaling:                      # instead of "normalize: imagenet", the explicit numbers
        - { type: z-score, mean: 123.7, stddev: 58.4 }
        - { type: z-score, mean: 116.3, stddev: 57.1 }
        - { type: z-score, mean: 103.5, stddev: 57.4 }
      resize_type: interpolation-linear

  mlm:output:
    - name: trees
      tasks: [object-detection]
      result: { shape: [-1, 6], dim_order: [batch, box], data_type: float32 }
      variables: [agrotwin:plants]        # catalog id (§3.1)

  # What MLM does not have
  agrotwin:catalog: agrotwin-vars@1.0.0   # catalog version it was trained with
  agrotwin:res: 0.03 m                    # training resolution (UCUM)
  agrotwin:tiling: { patch: 1024, overlap: 128, merge: nms }
  agrotwin:valid_for:
    crop: [OLVEU]                         # EPPO
    region: [ES, PT, IT]                  # ISO 3166-1
    res_range: [0.01 m, 0.10 m]
  agrotwin:metrics: { f1: 0.94, dataset: grove-andalucia-2025 }

  license: CC-BY-4.0                      # SPDX
```

For inputs that are not bands (sensor series, ET0…), `variables:` is used with the catalog ids, just as in the output. A model trained with `cf:volume_fraction_of_condensed_water_in_soil` accepts any source that provides it, whether Finquet, another probe or a satellite product, with no per-provider adapters.

### 7.2 Using a model

```python
from agrotwin import model

detector = model("hf://paco/olive-tree-detector")
tw.plants = detector(tw.drone.rgb)

water = model("hf://paco/water-net")
tw.pred = water(soil=tw.finquet.soil_moisture, et0=tw.aemet.et0, ndvi=tw.sentinel2.ndvi)
```

With the card, the system does it all by itself: resampling to the training resolution, band selection and ordering, scaling and normalization, tiling with overlap, batching (also on GPU), merging of results (NMS, mosaic…) and conversion to the output variable.

Before running, it validates against your data:

```
⚠ olive-tree-detector: trained at 0.03 m, your flight is 0.08 m (within range, it is rescaled).
✖ olive-tree-detector: valid_for.crop = [OLVEU] (olive) and your twin is crop=VITVI (grapevine). Use force=True to ignore it.
```

### 7.3 Adapters per task, not per model

You do not need one adapter per model, but **one per task type**:

| `task` | Input | Output | Parallelization |
|---|---|---|---|
| `pixel_regression` | cube of bands/variables per pixel | continuous raster | pointwise |
| `pixel_classification` | same | categorical raster | pointwise |
| `segmentation` | image patches | categorical raster | focal (patch + overlap) |
| `detection` | image patches | points / boxes | focal + NMS |
| `timeseries` | series per pixel or per point | series / value | temporal |
| `point_regression` | variables at points | values at points | pointwise over table |
| `network_simulation` | network + demands or irrigation schedule | layers over nodes and pipes (pressure, flow) | network (whole network; parallel across scenarios) |

```python
from agrotwin.models import TaskAdapter

class DetectionAdapter(TaskAdapter):
    task = "detection"
    def prepare(self, card, inputs) -> Batches: ...   # resample, normalize, tile
    def infer(self, runtime, batch) -> Raw: ...       # calls onnx/torch/...
    def merge(self, card, raws) -> Layer: ...         # NMS, join tiles, to points
```

### 7.4 Search, wrap, train and publish

```python
from agrotwin import models, train

# Search
models.search(output="plants", crop="olive")
models.search(output="om", inputs_available=tw.layers())   # what can I use with what I already have

# Wrap an existing model that has no card (Prithvi, TerraTorch, sklearn...)
prithvi = model.wrap(
    "hf://ibm-nasa-geospatial/Prithvi-EO-2.0-300M",
    task="segmentation",
    inputs={"hls": tw.sentinel2.bands(["B02", "B03", "B04", "B8A", "B11", "B12"])},
    output="crop_type",
)

# Train: the card is generated automatically from the layers used
m = train(
    target=tw.lab.om,                                   # points with lab analyses
    inputs=[tw.sentinel1.vv, tw.sentinel2.ndvi.per_time("season"), tw.dem.slope],
    algo="lightgbm",
    cv="spatial",                                       # spatial cross-validation (blocks)
)
m.report()            # R², RMSE, variable importance, residual map
tw.om = m(tw.sentinel1.vv, tw.sentinel2.ndvi.per_time("season"), tw.dem.slope)

m.push("hf://paco/om-grove-andalucia")                 # publish with its card
```

---

## 8. Outputs and triggers

### 8.1 Outputs

Files are written with `layer.save("path.ext")` (GeoJSON, CSV, COG, Shapefile…; the format comes from the extension, and the path can be `s3://…`). Every other destination follows one form: `layer.output(format, uri, **options)`.

```python
tw.balance.per_zone("parcel").save("balance.geojson")
tw.om.save("s3://finquet/om_2026.tif")
tw.n_dose.output("isoxml", "file://rx_n.zip", product="UAN-32", machine="spreader_01")
tw.plants.per_zone("parcel").save("plants.csv")
tw.balance.today().per_zone("sector").output("modbus", "192.168.1.50:4001", scale=10)
tw.etc.per_zone("parcel").per_time("day").output("http", "https://api.finquet.es/etc", method="POST")
tw.balance.output("ngsi-ld", "http://orion:1026", entity_type="AgriParcel")
```

Each output writes the variable's standard metadata (§3.2): CF `standard_name` and `cell_methods` in NetCDF/Zarr/COG, UN/CEFACT `unitCode` and generated `@context` in NGSI-LD, ISOBUS DDI in ISOXML.

To create a new output format, implement `Sink.write(data, uri, **opts)`.

### 8.2 Triggers

```python
tw.on(tw.balance.per_zone("sector") < 20).output("modbus", "192.168.1.50:4001", value=1)
tw.every("monday 07:00").output(tw.etc.per_zone("parcel").per_time("week"), "geojson", "s3://reports/")
tw.on_new("sentinel2").output(tw.ndvi.per_zone("parcel"), "http", "https://api.finquet.es/ndvi")
```

---

## 9. The Twin

### 9.1 What it stores

```python
class Twin:
    name: str
    area: Area                 # outline, parcels, sectors, zones
    period: Period
    crop: str | dict           # per parcel if needed
    connectors: dict           # connected sources (credentials in a keystore, not in the YAML)
    layers: dict[str, Layer]   # named layers (tw.kc, tw.etc...)
    outputs: list              # outputs and triggers
    state: Store               # cache and computed values (live state)
```

### 9.2 Live state

```python
tw.run(every="1h")                   # refreshes sources and recomputes only what is affected
tw.balance.now()
tw.balance.at("2026-07-15")
tw.balance.per_zone("parcel").history().plot()
```

### 9.3 Scenarios

```python
no_irrigation = tw.scenario(irrigation=0)
more_n     = tw.scenario(n_dose=tw.n_dose * 1.2)
otro_kc   = tw.scenario(kc=tw.define_lookup("kc_fenologico", ...))

no_irrigation.balance.per_zone("parcel").compare(tw.balance)
```

A scenario is a lightweight copy of the twin with some layers replaced. It shares the cache of everything that does not change.

### 9.4 Save and reuse

```python
tw.save("grove.twin.yaml")
tw2 = Twin.load("grove.twin.yaml", area="grove_south.geojson")   # template on another farm
```

```yaml
# grove.twin.yaml  (Twin IR: list of nodes, see ir/twin.schema.json)
ir: agrotwin/1
catalog: 0.1.0
area: file://farm.geojson
period: "2026"
crop: olive

nodes:
  - { id: soil_moisture, op: finquet/soil_moisture@1, params: { devices: auto } }
  - { id: ndvi,          op: sentinel2/ndvi@1,        params: { cloud_max: 20 } }
  - { id: et0,           op: aemet/et0@1,             params: { station: auto } }
  - { id: rain,          op: aemet/rain@1,            params: { station: auto } }
  - { id: kc,            op: core/expr@1, inputs: [ndvi], params: { expr: "1.44 * ndvi - 0.1" } }
  - { id: etc,           op: core/mul@1,  inputs: [kc, et0] }
  - { id: sm_mm,         op: core/convert@1, inputs: [soil_moisture], params: { units: mm, depth: 60 cm } }
  - { id: balance,       op: core/expr@1, inputs: [sm_mm, etc, rain], params: { expr: "sm_mm - etc + rain" } }
  - { id: pred,          op: hf/water-net@1, inputs: [soil_moisture, et0, ndvi] }
  - { id: out_geojson,   op: geojson/write@1, inputs: [balance], params: { per_zone: [parcel], uri: "file://balance.geojson" } }
  - id: out_valve
    op: modbus/write@1
    inputs: [balance]
    params: { when: "balance.per_zone('sector') < 20", uri: "192.168.1.50:4001", value: 1 }
```

Each node is `{id, op@version, inputs, params}`; the `spec` (units, resolution, frequency…) is returned by the engine and is not written. Text formulas (`core/expr`) are the same ones written in Python (`tw.etc = tw.kc * tw.aemet.et0`): the SDKs and the editor build these nodes with `graph.add`, and that is why they produce the same file. Another complete example, case 11.1, is in [`ir/examples/water_balance.twin.yaml`](ir/examples/water_balance.twin.yaml).

### 9.5 Visual editor (Node-RED style for GIS)

- Each node is a connector, a rule, a model or an output.
- Each port has the **color of its variable**: `ndvi` only connects to a port that accepts `ndvi`.
- If the resolution or frequency do not match, an **automatic adapter** appears on the wire (⟶ interpolate, ⟶ sum, ⟶ broadcast) that can be opened and changed.
- What is drawn is exactly what `explain()` returns and what is saved in the `.twin.yaml`.

---

## 10. Agents

For an agent to use it well, everything has to be **describable, validatable and simulable before running**.

### 10.1 Everything describes itself

```python
tw.describe()
tw.sentinel2.describe()
tw.balance.describe()
model("hf://paco/water-net").describe()
```

```json
{
  "layer": "balance",
  "variable": "soil_water_balance",
  "units": "mm",
  "res": "10m",
  "freq": "1D",
  "formula": "finquet.soil_moisture.to('mm', depth='60cm') - etc + aemet.rain",
  "depends_on": ["finquet.soil_moisture", "etc", "aemet.rain"]
}
```

### 10.2 Plan before running

```python
tw.balance.per_zone("parcel").per_time("week").plan()
```

```
Plan: balance · 2026-01-01 → 2026-09-30 · 42 ha · 10 m
  download   sentinel2.ndvi   38 scenes (12 cached)      ~180 MB
  download   aemet.et0        273 days                   ~40 KB
  compute    kc → etc → balance   (fused, 1 pass)
  aggregate  by parcel, week
  estimated cost: 25 s · 0 € · 4 tiles × 9 time blocks
  warnings: 3 scenes with clouds > 20 % discarded
```

### 10.3 Errors that say how to fix themselves

```json
{
  "error": "UnitMismatch",
  "where": "finquet.soil_moisture - etc",
  "detail": "m3/m3 vs mm",
  "fix": ["finquet.soil_moisture.to('mm', depth='60cm')"]
}
```

### 10.4 Tools (MCP)

```python
tw.serve_mcp()
```

| Tool | What it does |
|---|---|
| `search(kind, query)` | searches connectors, variables and models |
| `describe(id)` | schema or card of anything |
| `define(name, formula)` | creates a layer (validates, does not execute) |
| `plan(expr)` | what it would do and how much it would cost |
| `get(expr, by, when)` | executes and returns data |
| `output(expr, format, uri)` | sends results |
| `scenario(changes)` | "what if…?" |

Example conversation:

> *"Which parcel has the most deficit this week and how much would need to be irrigated?"*
>
> → `get("balance", per_zone="parcel", when="last 7d")` → `get("etc - rain", per_zone="parcel", when="next 7d")` → answer

---

## 11. Complete examples

### 11.1 Water balance with AEMET + Sentinel-2 on one farm

```python
from agrotwin import Twin

tw = Twin("North Grove", area="farm.geojson", period="2026", crop="olive")
tw.connect("aemet")
tw.connect("sentinel2")
tw.read("soil_map.tif", name="soil", variable="taw")     # 30 m, mm/m
tw.read("irrigation.csv", name="irrigation", variable="irrigation", time="date")

tw.kc  = 1.44 * tw.sentinel2.ndvi(cloud_max=20) - 0.1
tw.etc = tw.kc * tw.aemet.et0

tw.depletion = water_balance(                      # @layerfn(kind="temporal") from §6.3
    etc=tw.etc,
    rain=tw.aemet.rain,
    irrigation=tw.irrigation.irrigation,
    taw=tw.soil.taw * 0.6,                         # root depth 0.6 m
)

tw.depletion.per_zone("parcel").plot()
tw.depletion.per_zone("parcel").per_time("week").save("depletion.geojson")
```

What the system does under the hood:

- Sentinel-2: 10 m, ~5 days → interpolated to daily.
- AEMET: point, daily → broadcast to the 10 m grid.
- Soil: 30 m, static → bilinear to 10 m.
- Irrigation: table by sector and date → rasterized by sector.
- `water_balance` is temporal, so it is rechunked into small tiles holding the whole series.

### 11.2 Drone: counting plants

```python
tw.read("flight_2026-09-12.tif", name="drone", variable="rgb")    # 3 cm

tw.plants = model("hf://paco/olive-tree-detector")(tw.drone.rgb)

tw.plants.per_zone("parcel").save("plants.csv")     # sum (extensive)
tw.plant_density = tw.plants.per_cell("10m")                   # plants per 10 m pixel
tw.plants.save("plants.geojson")
```

### 11.3 Fertilization map with NDVI + harvest

```python
from agrotwin.ops import management_zones

tw.connect("yield_monitor", "harvest_2025.shp", name="harvest")
tw.read("lab.csv", x="lon", y="lat", crs=4326)

tw.yield_map = tw.harvest.yield_.clean(outliers="iqr", headland="15m").interpolate("kriging")
tw.ndvi_max  = tw.sentinel2.ndvi.per_time("season", stat="max")

tw.zones = management_zones(tw.ndvi_max, tw.yield_map, n=3)          # kind="global"

tw.n_dose = model("agrotwin/n-balance")(
    zones=tw.zones,
    target_yield=tw.yield_map.per_zone(tw.zones, stat="p75"),
    soil_n=tw.lab.n_min,
    crop="olive",
)

tw.n_dose.output("isoxml", "file://rx_n_2026.zip", product="UAN-32", machine="spreader_01")
tw.n_dose.save("rx_n_2026.shp")
```

### 11.4 AI: predicting soil analyses from satellite

```python
from agrotwin import train

tw.connect("sentinel1")
tw.connect("dem")

features = [
    tw.sentinel1.vv.per_time("season", stat="median"),
    tw.sentinel1.vh.per_time("season", stat="median"),
    tw.sentinel2.bands("all").per_time("season", stat="median"),
    tw.sentinel2.ndvi.per_time("season", stat=["mean", "std"]),
    tw.dem.slope,
    tw.dem.twi,
]

m = train(target=tw.lab.om, inputs=features, algo="lightgbm", cv="spatial")
m.report()
# R² = 0.61 · RMSE = 0.32 % · top: ndvi_mean, twi, B11, vv

tw.om = m(*features)                       # continuous organic matter map
tw.om_unc = m.uncertainty(*features)       # uncertainty map

tw.om.save("om_2026.tif")
m.push("hf://paco/om-grove-andalucia")
```

### 11.5 NDVI + irrigation network (EPANET): from the crop to the network and back

NDVI is **not connected directly** to EPANET. They are related through two physical bridges: **the water the plant needs** and **the area each network element irrigates**.

```
NDVI (10 m pixel)
  │  the crop is more or less developed
  ▼
Kc  →  ETc = Kc · ET0          mm/day per pixel = liters/m²/day
  │
  │  BRIDGE 1: what area does each emitter or sector irrigate?   (.on / .per_zone)
  ▼
Need per emitter/sector        liters/day
  │
  │  BRIDGE 2: no flow rate is set, valves are opened for X hours
  ▼
Irrigation schedule            sector 3: open 9 h
  │
  ▼
EPANET                         with those valves open, what pressure and flow is there at each point?
  │
  ▼
Actual flow per emitter        depends on pressure (q = C·Pˣ)
  │
  │  BRIDGE 1 in reverse: spread that flow over its area
  ▼
Applied irrigation (raster)    mm/day per pixel → goes back into the water balance
```

**With numbers.** Drip-irrigated olive grove, laterals every 7 m and 4 l/h emitters every 1 m, so **each emitter irrigates 7 m²**:

| Step | Calculation | Result |
|---|---|---|
| Pixel NDVI | Sentinel-2 | 0.60 |
| Kc | 1.44 · 0.60 − 0.1 | 0.76 |
| ETc | 0.76 · 6 mm (ET0 from SIAR) | 4.6 mm/day = 4.6 l/m²/day |
| Gross need | 4.6 / 0.9 efficiency | 5.1 l/m²/day |
| **Bridge 1**: per emitter | 5.1 l/m² · 7 m² | **36 l/day per emitter** |
| **Bridge 2**: irrigation time | 36 l / 4 l/h | **9 h of irrigation** in that sector |

EPANET simulates "I open sector 3 for 9 h (at the same time as 4 and 5)" and returns, for example:

- Emitter at the start of the lateral: 1.2 bar → 4.1 l/h.
- Emitter at the end, uphill: 0.6 bar → 2.9 l/h → **applies 30 % less than NDVI asked for**.

By spreading the actual flow over its 7 m² and taking it to the raster, the water balance shows that this zone falls short. It can be checked against the NDVI of the following weeks.

```python
from agrotwin import Twin, model

tw = Twin("North Grove", area="farm.geojson", period="2026", crop="olive")
tw.connect("siar", station="auto")
tw.connect("sentinel2")
tw.connect("dem")

# The network as a domain (generated or imported)
tw.network = tw.generate("drip_network", hydrant=(345120, 4189300),
                     lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
tw.network.elevation = tw.dem.elevation.on(tw.network.nodes)              # Grid → nodes (sampling)

# 1. Agronomy: need per pixel
tw.etc = (1.44 * tw.sentinel2.ndvi - 0.1) * tw.siar.et0           # mm/day

# Bridge 1: from pixels to sectors (sum over their area: mm·m² → liters)
tw.demand = (tw.etc / 0.9).per_zone(tw.network.sectors)                  # liters/day per sector

# Bridge 2: from liters to hours of open valve
tw.schedule = tw.demand / tw.network.sectors.nominal_flow        # hours per sector

# 2. Hydraulics: EPANET is just another model (task: network_simulation)
tw.pressure = sim.pressure                                         # Layer over Network.nodes
tw.caudal_emisor = sim.emitter_flow                               # actual l/h per emitter

# 3. Back again: actual flow per emitter → mm over its area
tw.actual_irrigation = (tw.caudal_emisor * tw.schedule).on(tw.grid)      # mm/day per pixel

# 4. Close the balance with the actual irrigation, not the theoretical one
tw.depletion = water_balance(etc=tw.etc, rain=tw.siar.rain,
                             irrigation=tw.actual_irrigation, taw=tw.soil.taw * 0.6)

# Analysis and outputs
tw.pressure.per_zone("sector", stat="min")                                     # Network → Polygons
tw.pressure.along(tw.network.path("H-01", "E-0841")).plot()            # pressure profile
tw.scenario(emitter_clogging=0.15).actual_irrigation.per_zone("sector") \
    .compare(tw.actual_irrigation.per_zone("sector"))                          # what happens if 15 % clogs?
tw.on(tw.pressure.per_zone("sector", stat="min") < 1.0).output("modbus", "192.168.1.50:4002", value=0)
tw.pressure.save("pressures.geojson")
```

The two directions of the relationship:

1. **Agronomy → hydraulics (how much and for how long).** NDVI decides the need, the need decides the irrigation time per sector, and EPANET checks whether the network can deliver it.
2. **Hydraulics → agronomy (how much actually arrived).** EPANET says how much water comes out of each emitter, and that goes back to the field in mm. This shows where the network is not uniform and what impact that has on the crop.

### 11.6 Other domains in action

```python
# Dose actually applied by the fertilizer spreader (Tracks → Grid) versus the prescribed one
tw.connect("isobus", "tasks_2026-03.zip", name="spreader")
tw.actual_dose = tw.spreader.rate.on(tw.grid, width="24m")
(tw.actual_dose - tw.n_dose).per_zone("zone").plot()

# Canopy volume from drone LiDAR (PointCloud → Points per tree)
tw.read("lidar_flight.laz", name="lidar")
tw.volumen_copa = tw.lidar.canopy_volume.on(tw.plants)          # one value per tree

# Moisture by depth (depth dimension)
tw.finquet.soil_moisture.over_depth("0-60cm").to("mm")

# Schedule irrigation during cheap hours (Scalar over time)
tw.connect("ree", name="power_price")                                    # hourly electricity tariff
tw.optimal_schedule = optimize_schedule(tw.schedule, cost=tw.power_price.price, network=tw.network)
```

---

## 12. Internal architecture

### 12.1 Overview

```
   SDKs: Python · JS · Rust · CLI · MCP · web editor   (syntactic sugar only)
                                   │
                                   ▼
        Twin IR: lazy graph of layers (DAG: connector · rule · model · sink)
                                   │
                                   ▼
          Engine (Rust): catalog · units · spec inference · explain
                                   │
                                   ▼
          Optimizer  ──  pushdown · fusion · common subexpressions · working grid
                                   │
                                   ▼
          Physical plan  ──  tasks = (node, spatial tile, time block)
                                   │
                    ┌──────────────┼──────────────────┐
                    ▼              ▼                  ▼
                 threads       processes         Dask / Ray / GPU
                    │              │                  │
                    └───────► content-addressed cache ◄───┘
                           (Zarr · COG · GeoParquet)
```

It is the same pattern as a database: **query → logical plan → optimization → physical plan → execution**.

**The API is the IR, not a library.** All the semantics (units, alignment, validation, optimization) live in a single engine written in Rust. The SDKs only build the graph, so adding JS, Rust or another language does not duplicate logic. Details in [§12.8](#128-language-independent-engine) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

### 12.2 The graph

Each `Layer` is a node of a DAG. In the IR a node is just `{id, op, inputs, params}`; the engine adds the `spec`, the `kind` and the key:

```rust
struct Node {
    op: OpId,                   // "sentinel2/ndvi@1", "core/mul@1", "core/expr@1", "hf/water-net@1"
    inputs: Vec<NodeRef>,
    params: Params,
    spec: LayerSpec,            // variable, units, domain, res, freq, crs, resample (inferred)
    kind: Kind,                 // pointwise | focal | temporal | zonal | global | network | source | sink
}

impl Node {
    fn key(&self) -> Hash {     // stable hash → cache key
        blake3(&self.op, &self.params, self.inputs.iter().map(|i| i.key()))
    }
}
```

When the node is created (`graph.add`, which each SDK calls on the spot) **spec inference** takes place: units of the result (`mm/d · 1 = mm/d`), working resolution and frequency, and compatibility validation. Unit errors surface here, before anything is downloaded.

### 12.3 Node types and how they are parallelized

| `kind` | Example | How it is split |
|---|---|---|
| `source` | `sentinel2.ndvi` | by scene × tile (partial COG read) |
| `pointwise` | `kc * et0` | any tile × time block, fully in parallel |
| `focal(halo)` | slope, CNN | tiles with overlap (halo) that is trimmed at the end |
| `temporal` | cumulative balance, LSTM | rechunk: small spatial tiles with the whole series |
| `zonal` | `per_zone("parcel")` | map (partial per tile) → reduce (combine) |
| `global` | kriging, k-means | sampling → global fit → pointwise application by tiles |
| `network` | EPANET, upstream/downstream | the whole network at once; in parallel across scenarios, farms or independent time steps |
| `sink` | `output(...)` | per-tile write (COG/Zarr) or at the end (GeoJSON) |

### 12.4 The optimizer

Rewrite rules over the DAG:

1. **Spatial pushdown**: clip to the boundary (bbox + mask) in the read itself.
2. **Band and date pushdown**: request only the bands the formula uses and only the dates in the period (plus the margin the interpolation needs).
3. **Aggregation pushdown**: if the output is `per_zone("parcel")` and everything is `pointwise` + `intensive`, it can sometimes be aggregated first and computed over far fewer values.
4. **Fusion**: a chain of `pointwise` nodes (`1.44*ndvi - 0.1`, then `* et0`, then `- rain`) is compiled into **a single kernel** (numexpr from the Python plugin at first; native in Rust later). One pass per block and no intermediate arrays.
5. **Common subexpressions**: nodes with the same `key` are computed once.
6. **Working grid choice**: the minimum resolution that satisfies the output.
7. **Adapter insertion**: resample, reprojection, unit conversion and point→grid broadcast, as explicit nodes (these are what `explain()` shows).

### 12.5 Tiles and global grid

- A **fixed global grid** is used per CRS (constant origin and tile size, e.g. 512×512 px at 10 m in UTM).
- Each task is `(node.key, tile_id, time_block)`.
- Since the grid is fixed, neighboring farms, scenarios and templates **share tiles in the cache**.

### 12.6 Content-addressed cache and incremental recomputation

- Key: `hash(node + inputs) + tile + time block`.
- Storage: **Zarr** for raster-time cubes, **COG** for raster outputs and **GeoParquet** for points and vectors.
- **Incremental**: if a new Sentinel-2 scene arrives, only the tasks whose time block includes it are invalidated, along with their downstream propagation. The rest comes from the cache.
- Scenarios: only the nodes that depend on the substituted layer are recomputed.

### 12.7 Executors

```python
tw.compute(tw.balance, executor="local")                 # threads (GDAL/numpy release the GIL)
tw.compute(tw.balance, executor="processes:8")
tw.compute(tw.balance, executor="dask://scheduler:8786")
tw.compute(tw.plants,  executor="gpu", batch=16)         # automatic model batching

Twin.batch(["farm1.geojson", "farm2.geojson"], template="grove.twin.yaml") \
    .compute("balance", executor="ray://cluster")        # parallelism across twins
```

The executor only receives a list of tasks with dependencies, so it is interchangeable.

### 12.8 Language-independent engine

To be able to plug in Python, JS, Rust or another language without rewriting anything, the system is split into four contracts:

| Contract | What it is | Format |
|---|---|---|
| **Twin IR** | the graph: nodes `{id, op@version, inputs, params}` | protobuf + JSON Schema; the `.twin.yaml` is its serialization |
| **Engine API** | `session.open`, `graph.add`, `explain`, `plan`, `run`, `describe`, `plugins.register`, `cache.invalidate` | the same in every binding (PyO3, napi-rs, WASM, gRPC) |
| **Plugins** | `Operator { manifest, infer, compute }`; connector, model and sink are particular cases | native Rust runtime, in-process (Python/JS), WASM component or remote |
| **Data** | chunks `(data, spec, tile, time_block)` | Arrow/GeoArrow for tables and vector, DLPack for ndarrays, zero-copy |

Rules:

- **All the semantics live in the engine.** An SDK never infers units or validates on its own.
- **Declared portability.** Each plugin declares what it needs (`requires: python>=3.11`). A twin with a Python `@layerfn` opened from JS fails in `plan()` with a `fix`, not halfway through execution. The default portable path is text rules and ONNX models.
- **Verified parity.** A common suite (`tests/conformance/`: IR + inputs + expected output) that every binding passes in CI.

More detail in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## 13. Technology stack and languages

### 13.1 Principle

**Do not rewrite the geospatial core.** Reprojection, raster tools and vector tools already exist in C/C++ (GDAL, PROJ, GEOS), have been optimized for decades and are the foundation of QGIS, PostGIS, rasterio or GeoPandas.

What is ours is the **orchestration**: IR, graph, optimizer, planner, cache and expression fusion.

```
┌─────────────────────────────────────────────────────────────┐
│  SDKs: Python · JS · Rust · CLI · MCP · web editor          │  ← user / agent
├─────────────────────────────────────────────────────────────┤
│  Twin IR (protobuf / JSON Schema, .twin.yaml)               │  ← common contract
├─────────────────────────────────────────────────────────────┤
│  Own engine in Rust from phase 1: catalog, units,           │  ← own code
│  inference, optimizer, planner, cache, scheduler            │
├─────────────────────────────────────────────────────────────┤
│  Plugins / kernels: native Rust · Python (xarray, numexpr,  │  ← Python at first,
│  torch) · WASM · remote                                     │    then hot paths in Rust
├─────────────────────────────────────────────────────────────┤
│  Existing engines (C/C++)                                   │  ← do not rewrite
│  GDAL · PROJ · GEOS · Arrow/GeoArrow · DuckDB spatial       │
└─────────────────────────────────────────────────────────────┘
```

### 13.2 What to use for each thing

| Task | Engine | From Python |
|---|---|---|
| Reprojection | PROJ (C++) | `pyproj` |
| Raster warp / resampling | GDAL (C++) | `rasterio`, `odc-geo`, `rioxarray` |
| COG / STAC reading | GDAL + HTTP range requests | `rasterio`, `odc-stac`, `pystac-client` |
| Raster-time cubes | Zarr | `xarray`, `zarr` |
| Vector geometry | GEOS (C++) | `shapely 2` (vectorized), `geopandas` |
| Columnar vector | Arrow / GeoArrow | `pyarrow`, `geoarrow`, GeoParquet |
| Spatial SQL | DuckDB spatial | `duckdb` |
| Zonal stats / rasterize | `exactextract`, GDAL | `exactextract`, `rasterio.features` |
| Interpolation (kriging, IDW) | — | `pykrige`, `scipy`, `gstools` |
| Per-pixel formulas | numexpr / LLVM | `numexpr`, `numba`, `jax` |
| Units | UCUM in the engine (Rust) | exposed by the binding |
| Models | ONNX Runtime, PyTorch | `onnxruntime`, `torch`, `lightgbm`, `huggingface_hub` |
| GPU | CUDA | `cupy`, RAPIDS `cuspatial` |
| Parallelism | — | `dask`, `ray` or own scheduler |

### 13.3 Why Rust (and not C/C++) for our own part

- **Safe concurrency**: the tile planner is highly parallel, and Rust prevents memory errors and race conditions at compile time.
- **Ecosystem**: `arrow-rs`, `DataFusion`, `Polars`, `zarrs`, `geo` and `rstar` (GeoRust), `rayon`, and `gdal` and `proj` bindings.
- **Integration**: with **PyO3 + maturin** a module is compiled that is imported like a normal Python package (this is how Polars, Ruff or pydantic-core do it).
- **WebAssembly**: the same core can be compiled for the browser (node editor) or mobile.

What is Rust **from the start**: the control plane (IR, catalog, units, inference, optimizer, planner, cache keys). It is pure, small logic, and it is what all the languages have to share.

What moves to Rust **only after measuring** (it starts as a Python plugin):

1. Expression fusion: compiling the pointwise subgraph into a kernel.
2. Raster reading and alignment that rasterio/xarray do today.
3. Per-pixel temporal operators (cumulative water balance over millions of pixels).
4. Spatial indexes of many points (`rstar`) for sensors, plants and yield monitor.

---

## 14. Package structure

The engine and the contracts are neutral; Python is just another binding (see [§12.8](#128-language-independent-engine)).

```
agrotwin/
├── README.md
├── docs/                         # ARCHITECTURE.md, ROADMAP.md, EXAMPLES.md, SHARING.md
├── ir/                           # Twin IR: protobuf + JSON Schema (source of truth)
│   ├── twin.proto
│   └── twin.schema.json
├── catalog/
│   ├── variables.yaml            # index: alias → standard id (CF, ICASA, AGROVOC…), UCUM, cell_methods
│   ├── variables.schema.json     # JSON Schema of the catalog (validated in CI)
│   ├── crops.yaml                # crop alias → EPPO
│   └── context.jsonld            # generated from variables.yaml (not edited by hand)
├── engine/                       # Rust crate: all the semantics
│   ├── Cargo.toml
│   └── src/
│       ├── session.rs            # engine API: open, add, explain, plan, run, describe
│       ├── catalog.rs            # loading of variables.yaml, space/time rules
│       ├── units.rs              # UCUM
│       ├── expr.rs               # formula parser from text → safe AST
│       ├── graph/                # node, kinds, keys (hash), infer (spec), explain
│       ├── domains/              # grid, points, lines, polygons, network, tracks, pointcloud, scalar
│       ├── transfer.rs           # .on(): domain-change rules
│       ├── optimizer/            # pushdown, fusion, cse, adapters (resample, reprojection, broadcast)
│       ├── planner/              # global grid, tiles, tasks (node, tile, time_block), cost
│       ├── cache/                # Zarr / COG / GeoParquet by key, incremental invalidation
│       ├── scheduler/            # local executor (rayon/tokio), remote task protocol
│       ├── models/               # twin-model.yaml card (STAC MLM), adapters by task
│       └── plugins/              # Operator trait, manifest, runtimes (native, inproc, wasm, remote)
├── plugins/
│   ├── core/                     # Rust: arithmetic, where/clip, indices (ndvi, ndre…), FAO-56
│   ├── onnx/                     # Rust: ONNX models (ort)
│   ├── sinks/                    # Rust: geojson, cog, csv, isoxml, modbus, http, ngsi_ld
│   └── python/                   # initial in-process plugins
│       ├── connectors/           # sentinel1, sentinel2, aemet, siar, finquet, dem, file, yield_monitor
│       ├── interpolate.py        # idw, kriging
│       └── zones.py              # management_zones
├── bindings/
│   ├── python/                   # `agrotwin` package (PyO3 + maturin)
│   │   ├── pyproject.toml
│   │   └── agrotwin/
│   │       ├── __init__.py       # Twin, Layer, model, train, layerfn, v
│   │       ├── twin.py           # Twin: sugar over Session
│   │       ├── layer.py          # Layer: operators → graph.add
│   │       ├── layerfn.py        # @layerfn → in-process plugin
│   │       ├── connector.py      # Connector, connector(), spec(), Option, ApiKey
│   │       ├── train.py          # train(), spatial cv, push() (exports ONNX + card)
│   │       ├── executors.py      # dask://, ray://
│   │       └── interop.py        # Arrow / DLPack ⇄ xarray, geopandas
│   ├── js/                       # napi-rs (Node)
│   └── wasm/                     # wasm-bindgen (browser: validation, explain, plan)
├── server/                       # optional: IR over HTTP/gRPC, results via Arrow Flight
├── cli/                          # agrotwin search · info · run · publish · review · mcp (local MCP)
├── .github/workflows/index.yml   # nightly catalog index (HF → index.parquet → Pages)
├── web/                          # node editor (reads/writes .twin.yaml)
├── tests/
│   └── conformance/              # IR + inputs + expected output, common to all bindings
└── examples/
    ├── 01_water_balance.py
    ├── 02_plant_count.py
    ├── 03_fertilization.py
    ├── 04_lab_ai.py
    └── 05_ndvi_epanet.py
```

---

## 15. Roadmap

Each phase ends with a real case working. The control plane is Rust from phase 1; what starts in Python are the heavy kernels, as plugins. Details in [docs/ROADMAP.md](docs/ROADMAP.md).

| Phase | Goal | Content |
|---|---|---|
| **0 · Vocabulary and contract** | Make everything speak the same language | `variables.yaml` as an index over CF / STAC / ISOBUS DDI / EPPO / UCUM, with `cell_methods`, starting from the Finquet aliases; mappings verified one by one, generated JSON-LD `@context`. **Twin IR v0** and skeleton of the conformance suite |
| **1 · Minimal engine + Python** | Validate the layer model with the real engine | `engine/` in Rust (catalog, UCUM, inference, `explain`, `plan`, local executor), `plugins/core`, `sentinel2`/`aemet`/`file` connectors as Python plugins, PyO3 binding, `geojson`/`cog` outputs. **Case 11.1 working** |
| **2 · Models** | Plug-and-play AI | `twin-model.yaml` card compatible with STAC MLM, native ONNX plugin, `pixel`/`detection`/`points` adapters, `train()` with spatial CV, `push()` to HF. **Cases 11.2 and 11.4** |
| **3 · Live twin** | From script to system | `.twin.yaml` ⇄ IR, content-addressed cache, incremental recomputation, scenarios, triggers, `modbus`/`isoxml`. **Case 11.3** |
| **4 · Sharing** | Upload, rate and reuse without a server | flows with a typed signature, `search`/`run`/`publish`/`review` CLI, HuggingFace as registry, static catalog, local `agrotwin mcp`. See [docs/SHARING.md](docs/SHARING.md) |
| **5 · Multilanguage and agents** | The same twin from anywhere | JS and WASM bindings, optional gRPC/Arrow Flight server, WASM plugins, web node editor. **Conformance in Python, JS and WASM** |
| **6 · Performance** | Scale | profile real cases; hot kernels, fusion and temporal operators to Rust; distributed executors; GPU |

---

## 16. What already exists and how it differs

| Project | What it provides | What it lacks compared to agrotwin |
|---|---|---|
| [openEO](https://openeo.org/) | standard process API over data cubes, visual web editor, UDFs | oriented to large-scale remote sensing, no IoT sensors, no agronomic semantics or actuators |
| [FIWARE / NGSI-LD + Smart Data Models AgriFood](https://smartdatamodels.org/) | normalization of IoT and agricultural entities | not designed for rasters or multi-resolution cubes |
| [Fused.io](https://www.fused.io/) | serverless geospatial UDFs, LLM agents | commercial and generic, no agronomic variables or industrial outputs |
| [GeoLibre](https://github.com/opengeos/GeoLibre), [Geoflow](https://geoflow.dev/) | node editors for GIS | processing ETL, not a live twin |
| [TerraTorch](https://github.com/IBM/terratorch) | geospatial foundation models (Prithvi…) | models only, no data layer or twin |
| [ADAPT (AgGateway)](https://adaptframework.org/) | common data model for machinery | file exchange, not spatial computation |

What agrotwin brings is the combination:

1. **Agronomic variables with scale rules**, so that any layer fits with any other.
2. **Lazy layers with formulas**, so the user writes agronomy and not GIS.
3. **Models with a card**, which adapt themselves to the data.
4. **Live twin** with field outputs (Modbus, ISOXML) and scenarios.
5. **Designed for agents**: self-describing, validatable and with a plan before executing.

---



### 17.1 Mapping of pieces

|---|---|
| `Weather_Conexion` (SIAR, EAA, Open-Meteo, per-country factory) | **Connectors** `siar`, `eaa`, `open_meteo` |
| `Sensors_devices` | Sensor **connector** with canonical variables |
| `Soils/Soil_model` (texture) | Texture **layer** + pedotransfer **rule** → `taw` |
| `Irrigation_systems` (drip and pivot generators) | Generated **`Network` domain** (`tw.generate("drip_network", …)`) |
| `Epanet_lib` | **Model** with `task: network_simulation` |
| Irrigation scheduling | `hydraulics/scheduling.py`: need per sector → irrigation hours |
| Scenarios | `tw.scenario(...)` |
| `Charts`, `Time_series_analysis` | `.history()`, `.plot()` |
| `Chat_llm` | agent layer (MCP) |
| QGIS interface | **one more frontend**, alongside the web editor |



1. **Scheduling with the real crop**: a Kc per sector from NDVI instead of the monthly table.
2. **Irrigation and design according to variability**: different times per sector depending on vigor and soil, and sectorization that groups homogeneous zones.
3. **Closing the loop**: turning hydraulic non-uniformity (low pressure at the end of the lateral) into a measurable agronomic deficit (missing mm), and checking it against later NDVI.
4. **Combined scenarios**: clogging, heat waves, simultaneous sectors, electricity tariff.
5. **Independence from QGIS**: running it on a server, on a schedule with the forecast, and integrating it with Finquet or with agents.
6. **Shared connectors**: weather, sensors and soil common with the rest of the twins.


### 17.3 Costs and risks

- **Refactoring**: the scheduling logic is mixed with the interface (`guis/dock/drip_irrigation/Tab_irrigation_scheduling.py`) and about 48 files depend on QGIS.
- **Calibration**: the NDVI → Kc relationship has to be validated per crop (olive, vine, maize). See, for example, Bellvert et al. (2023), *Water* 15(14):2506, doi:10.3390/w15142506.
- **Data**: on small farms, with clouds or with canopies that do not cover the pixel (drip-irrigated olive grove), Sentinel-2 at 10 m contributes less.

### 17.4 Proposed path

2. **Afterwards**: Kc per sector from NDVI as an optional source.
