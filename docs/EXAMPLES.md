# Ejemplos con la API de Python

Recorrido de menos a más. Todo lo que se escribe aquí construye un **grafo lazy**: no se descarga ni se calcula nada hasta `.load()`, `.plot()` u `.output()`. Por debajo, cada línea es un nodo del Twin IR que valida el motor ([ARCHITECTURE.md](ARCHITECTURE.md)).

```bash
pip install agrotwin            # rueda con el motor Rust incluido (PyO3)
```

---

## 1. Primer gemelo

```python
import os
from agrotwin import GemeloDigital

gd = GemeloDigital("Olivar Norte", area="finca.geojson", period="2026", crop="olive")

gd.connect("aemet", api_key=os.environ["AEMET_KEY"])
gd.connect("sentinel2", api_key=os.environ["CDSE_KEY"])

gd.kc  = 1.44 * gd.sentinel2.ndvi - 0.1
gd.etc = gd.kc * gd.aemet.et0

gd.etc.by("parcel", "week").plot()
```

`crop="olive"` se resuelve al código EPPO `OLVEU`.

---

## 2. Explorar lo que hay

```python
>>> gd.sentinel2.layers()
['ndvi', 'ndwi', 'ndre', 'bands', 'scl']

>>> gd.sentinel2.ndvi
Layer(ndvi · 1 · [-1, 1] · 10m · ~5D · EPSG:32630 · resample=bilinear/interpolate · src=sentinel2)

>>> gd.aemet.et0.describe()
{"variable": "et0", "id": "cf:water_potential_evapotranspiration_amount", "match": "broad",
 "units": "mm/d", "domain": "Points(1 estación)", "freq": "1D", "cell_methods": {"area": "mean", "time": "sum"}}
```

---

## 3. Ver cómo se calcula

```python
>>> gd.etc.explain()
etc  [10m · 1D · mm/d]
 └─ multiply
     ├─ kc  ← rule "1.44 * ndvi - 0.1"
     │    └─ ndvi ← sentinel2         [10m · ~5D]   ⟶ interpolate a 1D
     └─ et0 ← aemet:5402 (Córdoba)    [point · 1D]  ⟶ broadcast a rejilla 10m
```

Los `⟶` son adaptadores que el motor inserta solo, según las reglas de cada variable.

---

## 4. Errores antes de ejecutar

```python
>>> gd.connect("finquet", api_key=os.environ["FINQUET_KEY"])
>>> gd.balance = gd.finquet.soil_moisture - gd.etc
UnitMismatch: finquet.soil_moisture - etc  (m3/m3 vs mm/d)
  fix: finquet.soil_moisture.to('mm', depth='60cm')

>>> gd.balance = gd.finquet.soil_moisture.to("mm", depth="60cm") - gd.etc + gd.aemet.rain
```

El error sale al **escribir** la línea, no al ejecutar.

---

## 5. Plan y coste

```python
>>> gd.plan(gd.balance.by("parcel", "week"))
Plan: balance · 2026-01-01 → 2026-09-30 · 42 ha · 10 m
  descargar  sentinel2.ndvi   38 escenas (12 en caché)   ~180 MB
  descargar  aemet.et0        273 días                   ~40 KB
  calcular   kc → etc → balance   (fusionado, 1 pasada)
  agregar    by parcel, week
  coste estimado: 25 s · 0 € · 4 tiles × 9 bloques temporales
  avisos: 3 escenas con nubes > 20 % descartadas
```

---

## 6. Obtener datos

```python
ndvi = gd.sentinel2.ndvi(cloud_max=20)            # opciones del conector

ndvi.load()                                       # xarray.DataArray (rejilla × tiempo)
ndvi.by("parcel").load()                          # GeoDataFrame: una fila por parcela
ndvi.by("parcel", "week").load().to_pandas()      # serie semanal por parcela
ndvi.at("2026-07-15").plot()
ndvi.configure(res="20m", resample="average")     # misma layer, otra escala
```

---

## 7. Reglas en texto

Útiles para la web, los agentes y las plantillas `.twin.yaml`. Se parsean (no hay `eval`) y dan el mismo grafo que los operadores.

```python
gd.define("kc",     "1.44 * ndvi - 0.1")
gd.define("etc",    "kc * et0")
gd.define("estres", "where(balance < 0.5 * taw, 1, 0)")

gd.define_lookup("kc_fenologico", by="phenology",
                 table={"brotacion": 0.50, "floracion": 0.65, "envero": 0.55, "reposo": 0.40})
```

---

## 8. Funciones propias con `@layerfn`

Las anotaciones son variables del catálogo; el motor alinea las entradas antes de llamar a la función.

```python
import numpy as np
from agrotwin import layerfn, v

@layerfn                                           # kind="pointwise" por defecto
def kc_olivo(ndvi: v.ndvi, fcover: v.fcover) -> v.kc:
    return np.clip(1.44 * ndvi - 0.1, 0.2, 0.9) * fcover

@layerfn(kind="temporal")                          # recibe la serie completa de cada píxel
def water_balance(etc: v.etc, rain: v.rain, irrigation: v.irrigation, taw: v.taw) -> v.depletion:
    dr = np.zeros_like(etc)
    for t in range(1, etc.sizes["time"]):
        dr[t] = np.clip(dr[t-1] + etc[t] - rain[t] - irrigation[t], 0, taw)
    return dr
```

Una `@layerfn` es un plugin Python: funciona desde Python, pero un gemelo que la use solo se podrá abrir desde JS con un ejecutor remoto. Si la lógica cabe en una regla de texto, mejor.

---

## 9. Balance de agua completo

```python
from agrotwin.ops.water import water_balance

gd.connect("file", "mapa_suelo.tif", as_="soil", variable="taw")                       # 30 m
gd.connect("file", "riegos.csv", as_="riego", variable="irrigation", time="fecha")

gd.depletion = water_balance(
    etc=gd.etc,
    rain=gd.aemet.rain,
    irrigation=gd.riego.irrigation,
    taw=gd.soil.taw * 0.6,                         # profundidad radicular 0,6 m
)

gd.depletion.by("parcel").plot()
gd.depletion.by("parcel", "week").output("geojson", "file://agotamiento.geojson")
```

---

## 10. Un conector propio

Solo se declara qué layers ofrece y cómo se descarga una ventana. Recortar, cachear y paralelizar lo hace el motor.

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
        return [Item(id=opts["station"], when=when)]          # qué hay, sin descargar

    def fetch(self, layer, item, window, **opts):
        rows = requests.get(f"{API}/{item.id}/{layer}", params=window.time).json()
        return points_table(rows, x="lon", y="lat", t="ts", value="v")

gd.connect("mi_estacion", station="EST-12")
gd.lluvia = gd.mi_estacion.rain.by(time="day")               # horas → día con time: sum
```

---

## 11. Modelos

```python
from agrotwin import model, models

models.search(output="plants", crop="olive")

gd.connect("file", "vuelo_2026-09-12.tif", as_="drone", variable="rgb")     # 3 cm
gd.plants = model("hf://paco/olive-tree-detector")(gd.drone.rgb)

gd.plants.by("parcel").output("csv", "file://plantas.csv")                  # suma (extensive)
gd.plants.output("geojson", "file://plantas.geojson")
```

Con la tarjeta (STAC MLM), el motor reescala, normaliza, trocea con solape, hace batching y une resultados. Antes de ejecutar valida cultivo, región y resolución:

```text
⚠ olive-tree-detector: entrenado a 0.03 m, tu vuelo es 0.08 m (dentro de rango, se reescala).
```

---

## 12. Entrenar y publicar

```python
from agrotwin import train

gd.connect("file", "analiticas.csv", as_="lab", x="lon", y="lat", crs=4326,
           columns={"MO": "om", "P": "p_olsen", "K": "k"})
gd.connect("sentinel1", api_key=os.environ["CDSE_KEY"])
gd.connect("dem")

features = [
    gd.sentinel1.vv.by(time="season", stat="median"),
    gd.sentinel2.ndvi.by(time="season", stat=["mean", "std"]),
    gd.dem.slope,
    gd.dem.twi,
]

m = train(target=gd.lab.om, inputs=features, algo="lightgbm", cv="spatial")
m.report()                                   # R², RMSE, importancia, mapa de residuos

gd.om = m(*features)
gd.om.output("cog", "file://om_2026.tif")
m.push("hf://paco/om-olivar-andalucia")      # ONNX + tarjeta: usable desde cualquier lenguaje
```

---

## 13. Salidas y disparadores

```python
gd.n_dose.output("isoxml", "file://rx_n.zip", product="UAN-32", machine="abonadora_01")
gd.balance.today().by("sector").output("modbus", "192.168.1.50:4001", scale=10)
gd.balance.output("ngsi-ld", "http://orion:1026", entity_type="AgriParcel")

gd.on(gd.balance.by("sector") < 20).output("modbus", "192.168.1.50:4001", value=1)
gd.every("monday 07:00").output(gd.etc.by("parcel", "week"), "geojson", "s3://informes/")
gd.on_new("sentinel2").output(gd.kc.by("parcel"), "http", "https://api.finquet.es/kc")

gd.run(every="1h")                           # refresca y recalcula solo lo afectado
```

---

## 14. Escenarios

```python
sin_riego = gd.scenario(irrigation=0)
sin_riego.depletion.by("parcel").compare(gd.depletion.by("parcel"))
```

Un escenario solo recalcula lo que depende de la layer sustituida; el resto sale de caché.

---

## 15. Red de riego (resumen del caso 11.5)

```python
gd.connect("siar", station="auto")

gd.red = gd.generate("drip_network", hydrant=(345120, 4189300),
                     lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
gd.red.elevation = gd.dem.elevation.on(gd.red.nodes)

gd.necesidad = (gd.etc / 0.9).by(gd.red.sectors)                  # litros/día por sector
gd.programa  = gd.necesidad / gd.red.sectors.caudal_nominal       # horas por sector

gd.riego_real = (sim.emitter_flow * gd.programa).on(gd.grid)      # mm/día por píxel

gd.presion = sim.pressure
gd.presion.by("sector").min()
```

---

## 16. Guardar, reutilizar y ver el IR

```python
gd.save("olivar.twin.yaml")
gd2 = GemeloDigital.load("olivar.twin.yaml", area="olivar_sur.geojson")    # plantilla en otra finca

GemeloDigital.batch(["finca1.geojson", "finca2.geojson"], template="olivar.twin.yaml") \
    .compute("depletion", executor="processes:8")

gd.to_ir()          # el grafo neutro que recibe el motor
```

```json
{ "ir": "agrotwin/1", "catalog": "agrotwin-vars@1.0.0",
  "nodes": [
    { "id": "ndvi", "op": "sentinel2/ndvi@1" },
    { "id": "et0",  "op": "aemet/et0@1" },
    { "id": "kc",   "op": "core/expr@1", "inputs": ["ndvi"], "params": { "expr": "1.44 * ndvi - 0.1" } },
    { "id": "etc",  "op": "core/mul@1",  "inputs": ["kc", "et0"] } ] }
```

Ese mismo IR (o el `.twin.yaml`) se abre desde JS, desde el editor web o por MCP y da el mismo resultado.
