# Examples with the Python API

A walkthrough from simple to advanced. Everything written here builds a **lazy graph**: nothing is downloaded or computed until `.load()`, `.plot()` or `.output()`. Under the hood, each line is a Twin IR node that the engine validates ([ARCHITECTURE.md](ARCHITECTURE.md)).

```bash
pip install agrotwin            # wheel with the Rust engine included (PyO3)
```

---

## 1. First twin

```python
import os
from agrotwin import GemeloDigital

gd = GemeloDigital("Olivar Norte", area="finca.geojson", period="2026", crop="olive")

gd.connect("aemet", api_key=os.environ["AEMET_KEY"])
gd.connect("sentinel2", api_key=os.environ["CDSE_KEY"])

gd.kc  = 1.44 * gd.sentinel2.ndvi - 0.1
gd.etc = gd.kc * gd.aemet.et0

gd.etc.per_zone("parcel").per_time("week").plot()
```

`crop="olive"` resolves to the EPPO code `OLVEU`.

---

## 2. Exploring what is available

```python
>>> gd.sentinel2.layers()
['ndvi', 'ndwi', 'ndre', 'bands', 'scl']

>>> gd.sentinel2.ndvi
Layer(ndvi · 1 · [-1, 1] · 10m · ~5D · EPSG:32630 · resample=bilinear/interpolate · src=sentinel2)

>>> gd.aemet.et0.describe()
{"variable": "et0", "id": "cf:water_potential_evapotranspiration_amount", "match": "broad",
 "units": "mm/d", "domain": "Points(1 station)", "freq": "1D", "cell_methods": {"area": "mean", "time": "sum"}}
```

---

## 3. Seeing how it is computed

```python
>>> gd.etc.explain()
etc  [10m · 1D · mm/d]
 └─ multiply
     ├─ kc  ← rule "1.44 * ndvi - 0.1"
     │    └─ ndvi ← sentinel2         [10m · ~5D]   ⟶ interpolate to 1D
     └─ et0 ← aemet:5402 (Córdoba)    [point · 1D]  ⟶ broadcast to 10m grid
```

The `⟶` marks are adapters that the engine inserts on its own, following each variable's rules.

---

## 4. Errors before execution

```python
>>> gd.connect("finquet", api_key=os.environ["FINQUET_KEY"])
>>> gd.balance = gd.finquet.soil_moisture - gd.etc
UnitMismatch: finquet.soil_moisture - etc  (m3/m3 vs mm/d)
  fix: finquet.soil_moisture.to('mm', depth='60cm')

>>> gd.balance = gd.finquet.soil_moisture.to("mm", depth="60cm") - gd.etc + gd.aemet.rain
```

The error appears when you **write** the line, not when you run it.

---

## 5. Plan and cost

```python
>>> gd.plan(gd.balance.per_zone("parcel").per_time("week"))
Plan: balance · 2026-01-01 → 2026-09-30 · 42 ha · 10 m
  download   sentinel2.ndvi   38 scenes (12 cached)     ~180 MB
  download   aemet.et0        273 days                  ~40 KB
  compute    kc → etc → balance   (fused, 1 pass)
  aggregate  by parcel, week
  estimated cost: 25 s · 0 € · 4 tiles × 9 time blocks
  warnings: 3 scenes with clouds > 20 % discarded
```

---

## 6. Getting data

```python
ndvi = gd.sentinel2.ndvi(cloud_max=20)            # connector options

ndvi.load()                                       # xarray.DataArray (grid × time)
ndvi.per_zone("parcel").load()                          # GeoDataFrame: one row per parcel
ndvi.per_zone("parcel").per_time("week").load().to_pandas()      # weekly series per parcel
ndvi.at("2026-07-15").plot()
ndvi.configure(res="20m", resample="average")     # same layer, different scale
```

---

## 7. Text rules

Useful for the web, agents and `.twin.yaml` templates. They are parsed (there is no `eval`) and produce the same graph as the operators.

```python
gd.define("kc",     "1.44 * ndvi - 0.1")
gd.define("etc",    "kc * et0")
gd.define("estres", "where(balance < 0.5 * taw, 1, 0)")

gd.define_lookup("kc_fenologico", key="phenology",
                 table={"brotacion": 0.50, "floracion": 0.65, "envero": 0.55, "reposo": 0.40})
```

---

## 8. Custom functions with `@layerfn`

The annotations are catalog variables; the engine aligns the inputs before calling the function.

```python
import numpy as np
from agrotwin import layerfn, v

@layerfn                                           # kind="pointwise" by default
def kc_olivo(ndvi: v.ndvi, fcover: v.fcover) -> v.kc:
    return np.clip(1.44 * ndvi - 0.1, 0.2, 0.9) * fcover

@layerfn(kind="temporal")                          # receives the full series of each pixel
def water_balance(etc: v.etc, rain: v.rain, irrigation: v.irrigation, taw: v.taw) -> v.depletion:
    dr = np.zeros_like(etc)
    for t in range(1, etc.sizes["time"]):
        dr[t] = np.clip(dr[t-1] + etc[t] - rain[t] - irrigation[t], 0, taw)
    return dr
```

A `@layerfn` is a Python plugin: it works from Python, but a twin that uses it can only be opened from JS with a remote executor. If the logic fits in a text rule, that is better.

---

## 9. Full water balance

```python
from agrotwin.ops.water import water_balance

gd.connect("file", "mapa_suelo.tif", as_="soil", variable="taw")                       # 30 m
gd.connect("file", "riegos.csv", as_="riego", variable="irrigation", time="fecha")

gd.depletion = water_balance(
    etc=gd.etc,
    rain=gd.aemet.rain,
    irrigation=gd.riego.irrigation,
    taw=gd.soil.taw * 0.6,                         # root depth 0.6 m
)

gd.depletion.per_zone("parcel").plot()
gd.depletion.per_zone("parcel").per_time("week").output("geojson", "file://agotamiento.geojson")
```

---

## 10. A custom connector

You only declare which layers it offers and how to download a window. Clipping, caching and parallelizing are done by the engine.

```python
from agrotwin import Connector, connector, spec, ApiKey, Option

@connector("mi_estacion")
class MiEstacion(Connector):
    auth = ApiKey(env="MI_ESTACION_KEY")

    provides = {
        "rain": spec(variable="rain", units="mm", freq="1h"),
        "tair": spec(variable="air_temperature", units="Cel", freq="1h"),
    }
    options = {"station": Option(str)}

    def search(self, where, when, **opts):
        return [Item(id=opts["station"], when=when)]          # what is there, without downloading

    def fetch(self, layer, item, window, **opts):
        rows = requests.get(f"{API}/{item.id}/{layer}", params=window.time).json()
        return points_table(rows, x="lon", y="lat", t="ts", value="v")

gd.connect("mi_estacion", station="EST-12")
gd.lluvia = gd.mi_estacion.rain.per_time("day")               # hours → day with time: sum
```

---

## 11. Models

```python
from agrotwin import model, models

models.search(output="plants", crop="olive")

gd.connect("file", "vuelo_2026-09-12.tif", as_="drone", variable="rgb")     # 3 cm
gd.plants = model("hf://paco/olive-tree-detector")(gd.drone.rgb)

gd.plants.per_zone("parcel").output("csv", "file://plantas.csv")                  # sum (extensive)
gd.plants.output("geojson", "file://plantas.geojson")
```

With the card (STAC MLM), the engine rescales, normalizes, tiles with overlap, batches and merges results. Before executing it validates crop, region and resolution:

```text
⚠ olive-tree-detector: trained at 0.03 m, your flight is 0.08 m (within range, it is rescaled).
```

---

## 12. Train and publish

```python
from agrotwin import train

gd.connect("file", "analiticas.csv", as_="lab", x="lon", y="lat", crs=4326,
           columns={"MO": "om", "P": "p_olsen", "K": "k"})
gd.connect("sentinel1", api_key=os.environ["CDSE_KEY"])
gd.connect("dem")

features = [
    gd.sentinel1.vv.per_time("season", stat="median"),
    gd.sentinel2.ndvi.per_time("season", stat=["mean", "std"]),
    gd.dem.slope,
    gd.dem.twi,
]

m = train(target=gd.lab.om, inputs=features, algo="lightgbm", cv="spatial")
m.report()                                   # R², RMSE, importance, residual map

gd.om = m(*features)
gd.om.output("cog", "file://om_2026.tif")
m.push("hf://paco/om-olivar-andalucia")      # ONNX + card: usable from any language
```

---

## 13. Outputs and triggers

```python
gd.n_dose.output("isoxml", "file://rx_n.zip", product="UAN-32", machine="abonadora_01")
gd.balance.today().per_zone("sector").output("modbus", "192.168.1.50:4001", scale=10)
gd.balance.output("ngsi-ld", "http://orion:1026", entity_type="AgriParcel")

gd.on(gd.balance.per_zone("sector") < 20).output("modbus", "192.168.1.50:4001", value=1)
gd.every("monday 07:00").output(gd.etc.per_zone("parcel").per_time("week"), "geojson", "s3://informes/")
gd.on_new("sentinel2").output(gd.kc.per_zone("parcel"), "http", "https://api.finquet.es/kc")

gd.run(every="1h")                           # refreshes and recomputes only what is affected
```

---

## 14. Scenarios

```python
sin_riego = gd.scenario(irrigation=0)
sin_riego.depletion.per_zone("parcel").compare(gd.depletion.per_zone("parcel"))
```

A scenario only recomputes what depends on the replaced layer; the rest comes from cache.

---

## 15. Irrigation network (summary of case 11.5)

```python
gd.connect("siar", station="auto")

gd.red = gd.generate("drip_network", hydrant=(345120, 4189300),
                     lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
gd.red.elevation = gd.dem.elevation.on(gd.red.nodes)

gd.necesidad = (gd.etc / 0.9).per_zone(gd.red.sectors)                  # liters/day per sector
gd.programa  = gd.necesidad / gd.red.sectors.caudal_nominal       # hours per sector

gd.riego_real = (sim.emitter_flow * gd.programa).on(gd.grid)      # mm/day per pixel

gd.presion = sim.pressure
gd.presion.per_zone("sector", stat="min")
```

---

## 16. Save, reuse and view the IR

```python
gd.save("olivar.twin.yaml")
gd2 = GemeloDigital.load("olivar.twin.yaml", area="olivar_sur.geojson")    # template on another farm

GemeloDigital.batch(["finca1.geojson", "finca2.geojson"], template="olivar.twin.yaml") \
    .compute("depletion", executor="processes:8")

gd.to_ir()          # the neutral graph the engine receives
```

```json
{ "ir": "agrotwin/1", "catalog": "agrotwin-vars@1.0.0",
  "nodes": [
    { "id": "ndvi", "op": "sentinel2/ndvi@1" },
    { "id": "et0",  "op": "aemet/et0@1" },
    { "id": "kc",   "op": "core/expr@1", "inputs": ["ndvi"], "params": { "expr": "1.44 * ndvi - 0.1" } },
    { "id": "etc",  "op": "core/mul@1",  "inputs": ["kc", "et0"] } ] }
```

That same IR (or the `.twin.yaml`) opens from JS, from the web editor or through MCP and gives the same result.
