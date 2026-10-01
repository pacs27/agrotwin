# agrotwin

Gemelos digitales agronómicos basados en **layers**: datos con variable, unidades, resolución espacial y temporal y reglas de resampling, que se combinan con fórmulas, reglas y modelos de IA, y salen a cualquier formato (GeoJSON, ISOXML, Modbus, API…).

> **Todo es una variable, en un sitio y en un momento.**
> Tú pides variables; el sistema averigua cómo conseguirlas, alinearlas y calcularlas.

Documentos de apoyo:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): el motor, independiente del lenguaje (Twin IR + Rust + plugins).
- [docs/ROADMAP.md](docs/ROADMAP.md): las fases de implementación.
- [docs/EXAMPLES.md](docs/EXAMPLES.md): ejemplos paso a paso con la API de Python.
- [docs/SHARING.md](docs/SHARING.md): compartir flujos y modelos en HuggingFace, sin servidor y ejecutando en local.

Este documento explica **cómo se haría**, de arriba abajo:

1. [La API sencilla](#1-la-api-sencilla)
2. [Los conceptos](#2-los-conceptos)
3. [Variables: el idioma común](#3-variables-el-idioma-común)
   - [3.1 No inventamos variables: un índice sobre estándares](#31-no-inventamos-variables-un-índice-sobre-estándares)
4. [Layers](#4-layers)
   - [4.5 Dominios: dónde viven los valores](#45-dominios-dónde-viven-los-valores)
5. [Conectores: cómo nacen las layers](#5-conectores-cómo-nacen-las-layers)
6. [Reglas y funciones](#6-reglas-y-funciones)
7. [Modelos estilo HuggingFace](#7-modelos-estilo-huggingface)
8. [Salidas y disparadores](#8-salidas-y-disparadores)
9. [El GemeloDigital](#9-el-gemelodigital)
10. [Agentes](#10-agentes)
11. [Ejemplos completos](#11-ejemplos-completos)
12. [Arquitectura interna](#12-arquitectura-interna)
13. [Pila tecnológica y lenguajes](#13-pila-tecnológica-y-lenguajes)
14. [Estructura del paquete](#14-estructura-del-paquete)
15. [Hoja de ruta](#15-hoja-de-ruta)
16. [Qué existe ya y en qué se diferencia](#16-qué-existe-ya-y-en-qué-se-diferencia)

---

## 1. La API sencilla

Esto es todo lo que necesita saber un usuario para empezar:

```python
from agrotwin import GemeloDigital, model

gd = GemeloDigital("Olivar Norte", area="finca.geojson", period="2026", crop="olive")

gd.connect("aemet", api_key=AEMET_KEY)
gd.connect("sentinel2", api_key=CDSE_KEY)
gd.connect("finquet", api_key=FINQUET_KEY)

# Fórmulas con layers, como si fueran números
gd.kc      = 1.44 * gd.sentinel2.ndvi - 0.1
gd.etc     = gd.kc * gd.aemet.et0
gd.balance = gd.finquet.soil_moisture.to("mm", depth="60cm") - gd.etc + gd.aemet.rain

# Modelos de IA, como si fueran funciones
gd.pred = model("hf://paco/water-net")(gd.finquet.soil_moisture, gd.aemet.et0, gd.sentinel2.ndvi)

# Salidas
gd.balance.by("parcel").output("geojson", "file://balance.geojson")
gd.balance.today().by("sector").output("modbus", "192.168.1.50:4001")
```

Lo que **no** has tenido que hacer:

- Descargar escenas, recortarlas al contorno o filtrar nubes.
- Pasar la ET0 de una estación (un punto) a una rejilla de 10 m.
- Interpolar el NDVI (cada ~5 días) a diario.
- Promediar las sondas (cada 15 min) a diario.
- Convertir humedad volumétrica (m³/m³) a lámina (mm).
- Trocear el cálculo y paralelizarlo.

Todo eso lo decide el sistema a partir de **la variable** de cada layer.

---

## 2. Los conceptos

Solo hay cinco, y en el día a día se usan dos (el gemelo y las layers):

| Concepto | Qué es | Ejemplo |
|---|---|---|
| **Variable** | El *qué*: nombre canónico, unidades y cómo se comporta al cambiar de escala | `ndvi`, `et0`, `rain`, `plants`, `om` |
| **Layer** | Una variable sobre un **dominio** (rejilla, puntos, polígonos, red…), con frecuencia, rango de valores y receta. **Es lo único que circula por el sistema.** | `gd.sentinel2.ndvi` |
| **Receta** | De dónde sale una layer: **conector**, **regla** o **modelo** | `aemet`, `kc * et0`, `water-net` |
| **Salida** | A dónde va: fichero, protocolo, API | `geojson`, `modbus`, `isoxml` |
| **GemeloDigital** | El contenedor: dónde, cuándo, fuentes, layers con nombre, salidas y estado | `GemeloDigital("Olivar Norte", …)` |

```
GemeloDigital          dónde + cuándo + fuentes + layers con nombre + salidas + estado
 ├── connect(...)      conectores → fabrican layers   (gd.aemet.et0)
 ├── gd.x = fórmula    reglas     → layers derivadas  (gd.etc)
 ├── gd.x = modelo(…)  IA         → layers derivadas  (gd.plants)
 └── .output / .on     salidas    → geojson, csv, modbus, isoxml, api

Layer                  variable + dominio + tiempo + unidades + valores + resampling + receta
```

Una fuente es una receta sin entradas, una salida es una receta sin salida y un modelo de IA es una receta como cualquier otra. Por eso **cualquier pieza encaja con cualquier otra**.

---

## 3. Variables: el idioma común

La clave del diseño es que **las reglas de resampling y agregación viven en la variable**, no en el código de cada nodo. Así, cualquier layer se puede combinar con cualquier otra sin que nadie piense en resoluciones.

**agrotwin no inventa variables.** Cada variable es un alias corto (el que se escribe en las fórmulas) que apunta a un identificador de un estándar existente (ver [3.1](#31-no-inventamos-variables-un-índice-sobre-estándares)):

```python
from agrotwin import Variable

Variable("ndvi",          id="cf:normalized_difference_vegetation_index",     units="1",       values=(-1, 1),   space="intensive",   time="interpolate")
Variable("et0",           id="cf:water_potential_evapotranspiration_amount",  units="mm/d",    values=(0, 20),   space="intensive",   time="sum")
Variable("rain",          id="cf:lwe_thickness_of_precipitation_amount",      units="mm",      values=(0, 500),  space="intensive",   time="sum")
Variable("soil_moisture", id="cf:volume_fraction_of_condensed_water_in_soil", units="m3/m3",   values=(0, 0.6),  space="intensive",   time="mean")
Variable("plants",        id="agrotwin:plants",                               units="{count}",                   space="extensive",   time="static")
Variable("soil_class",    id="agrotwin:soil_class", classes=["arcilloso", "franco", "arenoso"],                  space="categorical", time="static")
Variable("om",            id="agrotwin:om",                                   units="%",       values=(0, 15),   space="intensive",   time="static")
```

Qué significa cada comportamiento:

| `space` | Al bajar resolución (agregar) | Al subir resolución | Ejemplos |
|---|---|---|---|
| `intensive` | media ponderada por área | bilinear | NDVI, temperatura, humedad, MO |
| `extensive` | suma | reparto proporcional al área | nº de plantas, kg cosechados |
| `categorical` | moda | nearest | tipo de suelo, zona de manejo |

| `time` | Al agregar (diario → semanal) | Al desagregar / rellenar huecos | Ejemplos |
|---|---|---|---|
| `interpolate` | media | interpolación lineal entre observaciones | NDVI, LAI |
| `sum` | suma | reparto uniforme | lluvia, ET0, riego |
| `mean` | media | repetir el último valor | humedad, temperatura |
| `static` | — | valor constante | suelo, plantas, MO |

**Unidades**: cada variable lleva unidades UCUM, que resuelve el motor (no `pint`, para que valga igual desde cualquier lenguaje). El sistema convierte automáticamente lo compatible (`mm` ↔ `m³/ha`, `kg/ha` ↔ `t/ha`) y **rechaza** lo que no tiene sentido físico (ver [errores](#errores-que-dicen-cómo-arreglarse)).

`space` y `time` son atajos legibles de los **`cell_methods` de CF**, que es como el estándar describe la agregación de una variable: `intensive` → `area: mean`, `extensive` → `area: sum`, `categorical` → `area: mode`; `sum` → `time: sum`, `mean` → `time: mean`, `interpolate` → `time: point` (observaciones instantáneas). El catálogo guarda los `cell_methods` y los atajos se derivan de ellos. Lo único propio es la regla para **subir** resolución (bilinear, reparto proporcional, nearest…), que CF no define.

El catálogo de variables es **compartido**: un `catalog/variables.yaml` versionado, en la línea de `canonical-variables.json` de Finquet. Conectores, modelos, editor visual y agentes usan los mismos alias.

### 3.1 No inventamos variables: un índice sobre estándares

Ningún estándar cubre todo, pero combinando unos pocos queda muy poco que inventar. El catálogo de agrotwin es **un índice**: alias corto → identificador estándar + unidades + `cell_methods`. Es el mismo patrón que usan Google Data Commons (ids estables sobre schema.org) o `cf-xarray` (alias sobre CF).

| Necesidad | Estándar que se usa | Ejemplos |
|---|---|---|
| Clima, suelo físico, ET, índices de vegetación | [**CF Standard Names**](https://cfconventions.org/Data/cf-standard-names/current/build/cf-standard-name-table.html) (v95, ~5.100 nombres) | `air_temperature`, `relative_humidity`, `dew_point_temperature`, `wind_speed`, `wind_from_direction`, `soil_temperature`, `canopy_temperature`, `surface_downwelling_shortwave_flux_in_air`, `volume_fraction_of_condensed_water_in_soil`, `normalized_difference_vegetation_index`, `leaf_area_index`, `water_evapotranspiration_amount`, `soil_mass_content_of_inorganic_nitrogen_expressed_as_nitrogen` |
| Cómo se agrega cada variable | **CF `cell_methods`** | `time: sum`, `area: mean` |
| Bandas de satélite y dron | **STAC** `bands` / `eo:common_name` | `red`, `nir`, `rededge`, `swir16` |
| Dosis, caudales y estados de maquinaria | **ISOBUS DDI** (el diccionario de ISOXML) | dosis prescrita y aplicada por superficie |
| Cultivos, plagas, enfermedades | **EPPO** | `OLVEU` (olivo) |
| Conceptos agronómicos sin magnitud física | **AGROVOC** | tipos de suelo, prácticas |
| Unidades | **UCUM** (y su equivalente **UN/CEFACT** para NGSI-LD) | `mm`, `m3/m3`, `kg/ha`, `{count}` |
| Tarjeta de modelo | **STAC MLM** (Machine Learning Model) | ver [7.1](#71-la-tarjeta-del-modelo) |

Lo que **no está en CF** (comprobado contra la v95): materia orgánica del suelo, conductividad eléctrica del suelo, humectación foliar, tensión matricial, rendimiento de cosecha y nº de plantas. Para esas, el orden de búsqueda es el diccionario de variables **ICASA/AgMIP** (modelos de cultivo) y luego **AGROVOC**. Solo lo que no esté en ninguno lleva un id propio con prefijo `agrotwin:`, y se documenta como tal.

Una entrada del catálogo:

```yaml
# catalog/variables.yaml
version: 1.0.0

soil_moisture:                                         # alias: lo que se escribe en las fórmulas
  id: cf:volume_fraction_of_condensed_water_in_soil    # identificador canónico
  match: exact                                         # exact | close | broad (SKOS)
  units: m3/m3                                         # UCUM
  values: [0, 0.6]
  cell_methods: { area: mean, time: mean }
  upsample: { space: bilinear, time: ffill }           # lo único propio
  dims: [depth]
  aliases: [soil_moisture]                             # nombres en otros sistemas (Finquet)

et0:
  id: cf:water_potential_evapotranspiration_amount
  match: broad                                         # ET0 FAO-56 es una ET potencial concreta (cultivo de referencia)
  units: mm/d
  cell_methods: { area: mean, time: sum }

plants:
  id: agrotwin:plants                                  # no existe en ningún estándar
  units: "{count}"
  cell_methods: { area: sum }
```

Reglas del catálogo:

1. **El id canónico es el del estándar.** El alias es solo comodidad: `gd.sentinel2.ndvi` y `normalized_difference_vegetation_index` son la misma variable.
2. **El tipo de equivalencia se declara** (`match`, como en SKOS): `exact` si es la misma magnitud, `close` o `broad` si es parecida. Un modelo que pide `exact` no acepta una `broad` sin avisar.
3. **Las unidades se guardan en UCUM**, aunque CF use sus unidades canónicas (K, kg m-2, m). La conversión es automática: `rain` en mm ↔ `lwe_thickness_of_precipitation_amount` en m.
4. **Los alias no se renombran nunca.** Si un alias cambia de significado, se marca `deprecated` y se crea otro. El catálogo sigue semver y los modelos declaran contra qué versión se entrenaron.
5. **Los alias de Finquet se respetan**: muchos ya coinciden con CF (`air_temperature`, `relative_humidity`, `soil_temperature`, `canopy_temperature`, `wind_speed`). Las diferencias de unidad (Finquet guarda `soil_moisture` en %) las resuelve la conversión de unidades.
6. **Los cultivos son códigos EPPO.** `crop="olive"` es un alias que se resuelve a `OLVEU`.

### 3.2 Cómo sale hacia fuera

El índice es lo que permite hablar con otros sistemas sin traducir a mano:

| Destino | Qué recibe |
|---|---|
| NetCDF / Zarr / COG | atributos CF: `standard_name`, `units`, `cell_methods` |
| STAC | `bands` con `common_name`; la tarjeta del modelo como STAC MLM |
| NGSI-LD (FIWARE) | entidades de [Smart Data Models AgriFood](https://smartdatamodels.org/) (`AgriParcel`, `AgriSoil`…) con `unitCode` UN/CEFACT; el `@context` JSON-LD **se genera** desde el catálogo, no se escribe a mano |
| ISOXML | DDI de ISOBUS en las prescripciones y en los datos aplicados |

NGSI-LD e ISOXML viven **en los bordes**, como conectores y salidas. No definen el modelo interno: NGSI-LD no está pensado para rasters ni cubos multirresolución (ver [§16](#16-qué-existe-ya-y-en-qué-se-diferencia)).

---

## 4. Layers

### 4.1 Qué es una layer

```python
class Layer:
    variable: Variable              # qué es
    units: str                      # puede diferir de la variable (se convierte)
    values: Range | Classes         # rango válido, nodata o clases
    domain: Domain                  # dónde viven los valores: Grid(10m), Points, Polygons, Network… (§4.5)
    dims: dict                      # dimensiones extra: depth, band, member…
    freq: str                       # "5D", "1D", "15min", "static"
    crs: str                        # "EPSG:32630"
    resample: Resample              # por defecto el de la variable; se puede sobrescribir
    recipe: Recipe                  # Connector | Rule | Model

    # API
    def load(self, where=None, when=None) -> Data      # ejecuta (lazy hasta aquí)
    def configure(self, **kw) -> "Layer"               # copia con otra configuración
    def to(self, units, **kw) -> "Layer"               # conversión de unidades
    def by(self, space=None, time=None) -> "Layer"     # agregación
    def on(self, domain) -> "Layer"                    # cambio de dominio (raster → red, red → raster…)
    def output(self, fmt, uri, **kw)                   # salida
    def explain(self) -> Tree                          # cómo se calcula
    def describe(self) -> dict                         # metadatos en JSON
```

```python
>>> gd.sentinel2.ndvi
Layer(ndvi · 1 · [-1, 1] · 10m · ~5D · EPSG:32630 · resample=bilinear/interpolate · src=sentinel2)
```

### 4.2 Las layers son lazy y tienen operadores

`gd.kc * gd.aemet.et0` **no calcula nada**: crea una layer nueva que recuerda la operación y sus entradas. Solo se ejecuta al hacer `.load()`, `.output()` o `.plot()`.

```python
etc = gd.kc * gd.aemet.et0            # Layer(etc · mm/d · 10m · 1D · src=rule)
deficit = (etc - gd.aemet.rain).clip(min=0)
estres = (gd.balance < 0.5 * gd.soil.taw).where(1, 0)
```

Al combinar dos layers distintas se aplican las reglas de alineación:

- **Resolución espacial**: la más fina de las entradas, salvo que el contexto o la salida pidan otra.
- **Frecuencia temporal**: la más fina, con las reglas `time` de cada variable.
- **CRS**: el de la primera layer raster, o el UTM local de la finca.

### 4.3 Configurar una layer

```python
ndvi    = gd.sentinel2.ndvi(cloud_max=20)                    # opciones del conector
ndvi_20 = ndvi.configure(res="20m", resample="average")      # misma layer, otra escala
ndvi_w  = ndvi.by(time="week")                               # agregada a semanas
ndvi_p  = ndvi.by(space="parcel")                            # media por parcela (intensive)
```

### 4.4 Ver cómo se calcula

```python
>>> gd.etc.explain()
etc  [10m · 1D · mm/d]
 └─ multiply
     ├─ kc  ← rule "1.44 * ndvi - 0.1"
     │    └─ ndvi ← sentinel2         [10m · ~5D]   ⟶ interpolate a 1D
     └─ et0 ← aemet:5402 (Córdoba)    [point · 1D]  ⟶ broadcast a rejilla 10m
```

### 4.5 Dominios: dónde viven los valores

Una layer es **una variable sobre un dominio**. El dominio dice *dónde* viven los valores: en píxeles, en puntos, en polígonos, en los nodos de una red… Todo lo demás (fórmulas, salidas, `explain()`, agentes) funciona igual sea cual sea el dominio.

```
Layer = variable × dominio × tiempo (× dimensiones extra)
```

#### Tipos de dominio

| Dominio | Dónde viven los valores | Ejemplos de layers |
|---|---|---|
| `Grid` | píxeles de una rejilla regular (o hexagonal, H3) | NDVI, ETc, MO, elevación, mapa de cosecha interpolado |
| `Points` | puntos con identidad propia | sensores, analíticas de suelo, árboles individuales, monitor de cosecha |
| `Lines` | líneas sin topología | hileras de cultivo, lindes, pasadas de maquinaria |
| `Polygons` | zonas | parcelas, sectores de riego, zonas de manejo, recintos SIGPAC |
| `Network` | **nodos y tramos** de un grafo con geometría y topología | presión en nodos, caudal en tuberías, diámetro, rugosidad |
| `Tracks` | puntos que se mueven en el tiempo | tractor (dosis aplicada real), dron, ganado con GPS |
| `PointCloud` | nube de puntos 3D | LiDAR o fotogrametría: altura y volumen de copa |
| `Scalar` | un único valor para toda la finca | tarifa eléctrica por periodo, dotación de la comunidad de regantes, precio |

`Points` con identidad propia permite hacer **gemelos a nivel de planta**: cada árbol es un punto con su historia (vigor, cosecha, tratamientos, fotos).

#### Dimensiones extra

Algunas variables necesitan otra dimensión además de espacio y tiempo. No son dominios, sino ejes adicionales de la layer:

| Dimensión | Para qué | Ejemplo |
|---|---|---|
| `depth` | perfil vertical | humedad del suelo a 10, 30 y 60 cm |
| `band` | espectro | bandas de Sentinel-2 o hiperespectral |
| `member` / `quantile` | incertidumbre | previsión meteorológica por miembros de ensemble, p10/p50/p90 de un modelo |

```python
gd.finquet.soil_moisture
# Layer(soil_moisture · m3/m3 · Points(4 sondas) · dims={depth: [10, 30, 60] cm} · 15min)

gd.finquet.soil_moisture.by(depth="0-60cm")      # integra el perfil (según reglas de la variable)
gd.aemet.rain_forecast.by(member="p90")          # escenario pesimista de la previsión
```

#### La red como dominio

Una red es geoespacial (cada nodo tiene coordenadas y cada tramo es una línea), pero además tiene **topología**: qué está conectado con qué y en qué dirección circula el agua.

```python
from agrotwin import Network

red = gd.generate("drip_network", hydrant=(345120, 4189300),
                  lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
# o bien: red = Network.from_inp("finca.inp")

red
# Network(1.240 nodos · 1.236 tramos · 12 sectores · EPSG:25830)

red.nodes      # id, tipo (hydrant|valve|emitter|junction), geometry (punto), area (m² que riega)
red.edges      # id, from, to, tipo (pipe|valve|pump), geometry (línea)
red.sectors    # Polygons: área regada por cada sector
```

Los atributos de la red son layers sobre nodos o sobre tramos:

```python
red.elevation      # Layer(elevation · m   · Network.nodes · static)
red.diameter       # Layer(diameter  · mm  · Network.edges · static)
red.roughness      # Layer(roughness · 1   · Network.edges · static)
red.emitter_q      # Layer(emitter_q · l/h · Network.nodes[emitter] · static)
```

Y operaciones que solo existen en un grafo:

```python
red.upstream("V-03")              # todo lo que alimenta la válvula V-03
red.downstream("H-01")            # todo lo que cuelga del hidrante
red.path("H-01", "E-0841")        # camino del hidrante a un emisor
gd.presion.along(red.path("H-01", "E-0841")).plot()   # perfil de presiones
```

#### Cambiar de dominio: `.on()`


| De → a | Regla | Ejemplo |
|---|---|---|
| Grid → Points / Network.nodes | `intensive`: muestrear en el punto | elevación del DEM en cada emisor |
| Grid → Network.nodes | `extensive`: sumar sobre el **área que riega cada nodo** | ETc (mm × m²) → litros por emisor |
| Grid → Polygons | `intensive`: media ponderada · `extensive`: suma | NDVI medio por parcela |
| Points → Network.nodes | ajustar al nodo más cercano | sensor de presión → nodo de la red |
| Network.nodes → Grid | repartir sobre su área | agua aplicada por emisor → mm por píxel |
| Network → Polygons | agregar por sector | presión mínima por sector |
| Tracks → Grid | rasterizar con el ancho de trabajo | dosis aplicada real por la abonadora |
| PointCloud → Grid | estadístico por celda | altura máxima de copa a 0,5 m |
| Scalar → cualquiera | broadcast | tarifa eléctrica igual en toda la finca |

```python
gd.red.elevation = gd.dem.elevation.on(gd.red.nodes)      # muestreo
gd.demanda = gd.etc.on(gd.red.nodes)                      # suma por área regada (mm → l)
gd.riego_real = sim.emitter_flow.on(gd.grid)              # reparto sobre el área de cada emisor
gd.dosis_real = gd.tractor.rate.on(gd.grid, width="24m")  # as-applied
```

El **área asociada a cada elemento** (los m² que riega un emisor, el polígono de un sector o el ancho de trabajo de una máquina) es lo que permite pasar entre dominios sin código de pegamento.

---

## 5. Conectores: cómo nacen las layers

Un **conector** se configura una vez (con su API key) y **fabrica layers**.

### 5.1 Usar un conector

```python
s1 = gd.connect("sentinel1", api_key=os.environ["CDSE_KEY"])

s1.layers()
# ['vv', 'vh', 'vv_vh_ratio', 'incidence_angle']

vv = s1.vv(orbit="descending", speckle_filter="lee")
# Layer(vv · dB · [-30, 5] · 10m · 6D · src=sentinel1)

s1.describe()     # opciones con su JSON Schema (para la web y los agentes)
```

Ejemplos de conectores:

| Conector | Layers | Tipo |
|---|---|---|
| `sentinel2` | `ndvi`, `ndwi`, `ndre`, `bands(...)`, `scl` | raster, ~5D |
| `sentinel1` | `vv`, `vh`, `vv_vh_ratio` | raster, 6D |
| `aemet`, `siar` | `et0`, `rain`, `tmax`, `tmin`, `rh`, `wind` | punto, 1D |
| `finquet` | `soil_moisture`, `irrigation`, sensores por variable canónica | punto, 15min |
| `dem` | `elevation`, `slope`, `aspect`, `twi` | raster, static |
| `file` | lo que diga el fichero (`.tif`, `.shp`, `.csv`, `.geojson`) | cualquiera |
| `yield_monitor` | `yield`, `moisture` | puntos, static |
| `lab` | `om`, `p_olsen`, `k`, `ph`, `n_min`… | puntos, static |

### 5.2 Crear un conector

Solo hay que declarar **qué layers ofrece** y **cómo se descarga una**. Recortar, cachear, alinear y paralelizar lo pone el framework.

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
        """Qué escenas existen (STAC). Sirve al planificador para estimar coste."""
        return stac_search("sentinel-1-grd", bbox=where.bbox, datetime=when, **opts)

    def fetch(self, layer, item, window, **opts) -> Data:
        """Descarga SOLO la ventana pedida de UNA escena (lectura parcial de COG)."""
        arr = read_cog(item.assets[layer], window=window)
        return speckle(arr, opts["speckle_filter"])
```

Lo importante del contrato:

- `search` devuelve **qué hay** sin descargar nada, y lo usa el `plan()`.
- `fetch` recibe una **ventana** (un tile y una fecha), no "toda la finca". Así el framework paraleliza y cachea por tile.
- Un conector de puntos (AEMET, sensores) implementa lo mismo, pero devuelve una tabla con geometría.

Un conector a partir de un fichero se crea sin código:

```python
gd.connect("file", "vuelo_2026-09.tif", as_="drone", variable="rgb")
gd.connect("file", "analiticas.csv", as_="lab", x="lon", y="lat", crs=4326,
           columns={"MO": "om", "P": "p_olsen", "K": "k"})      # mapeo a variables canónicas
```

---

## 6. Reglas y funciones

Hay tres formas de crear una layer derivada, de menos a más libertad.

### 6.1 Operadores (lo más simple)

```python
gd.kc  = 1.44 * gd.sentinel2.ndvi - 0.1
gd.etc = gd.kc * gd.aemet.et0
```

### 6.2 Reglas como texto (para la web y los agentes)

```python
gd.define("kc",  "1.44 * ndvi - 0.1")
gd.define("etc", "kc * et0")
gd.define("estres", "where(balance < 0.5 * taw, 1, 0)")

# Tablas de búsqueda
gd.define_lookup("kc_fenologico", by="phenology",
                 table={"brotacion": 0.50, "floracion": 0.65, "envero": 0.55, "reposo": 0.40})
```

El texto se parsea a un árbol (no se hace `eval`), se valida contra las variables del gemelo y se guarda igual que una fórmula escrita en Python.

### 6.3 Funciones Python (libertad total)

Cualquier función se convierte en nodo con `@layerfn`. Las anotaciones **son variables**; con eso el sistema sabe conectarla y alinear sus entradas.

```python
from agrotwin import layerfn, v
import numpy as np

@layerfn
def kc_olivo(ndvi: v.ndvi, fcover: v.fcover) -> v.kc:
    return np.clip(1.44 * ndvi - 0.1, 0.2, 0.9) * fcover
```

Dentro de la función recibes arrays (`xarray.DataArray`) **ya alineados** al mismo grid y fechas, y puedes usar numpy, scipy, xarray o lo que quieras.

Cada función declara **de qué tipo es**, para que el planificador sepa cómo paralelizarla ([§12.3](#123-tipos-de-nodo-y-cómo-se-paralelizan)):

```python
@layerfn(kind="pointwise")                 # por defecto: cada píxel es independiente
def kc_olivo(ndvi: v.ndvi) -> v.kc: ...

@layerfn(kind="focal", halo=1)             # necesita vecinos (1 píxel alrededor)
def slope(dem: v.elevation) -> v.slope: ...

@layerfn(kind="temporal")                  # necesita la serie completa de cada píxel
def water_balance(etc: v.etc, rain: v.rain, irrigation: v.irrigation, taw: v.taw) -> v.depletion:
    dr = np.zeros_like(etc)
    for t in range(1, etc.sizes["time"]):
        dr[t] = np.clip(dr[t-1] + etc[t] - rain[t] - irrigation[t], 0, taw)
    return dr

@layerfn(kind="zonal")                     # agrega por zonas (map-reduce)
def p90_by_zone(x: v.any, zones: v.zone) -> v.any: ...

@layerfn(kind="global")                    # necesita ver todo (kriging, k-means)
def management_zones(*layers, n: int = 3) -> v.zone: ...
```

Si quieres controlar tú la alineación:

```python
@layerfn(grid="native", freq="native")     # recibo cada entrada tal cual viene
def fusion_propia(ndvi: v.ndvi, lst: v.lst) -> v.eta: ...
```

---

## 7. Modelos estilo HuggingFace

### 7.1 La tarjeta del modelo

Cada modelo lleva un `twin-model.yaml` junto a sus pesos (en HuggingFace Hub o en local). La tarjeta habla **el mismo idioma de variables**, y eso permite adaptarlo automáticamente.

**No es un formato propio**: es un ítem STAC con la extensión [**STAC MLM**](https://github.com/stac-extensions/mlm) (Machine Learning Model, v1.6), escrito en YAML por comodidad. `push()` lo publica también como `model.stac.json`, así que cualquier catálogo STAC (Planetary Computer, Earth Engine, un pgSTAC propio) lo puede indexar y buscar. Lo que MLM no cubre va en campos con prefijo `agrotwin:`.

```yaml
stac_extensions: [https://stac-extensions.github.io/mlm/v1.6.0/schema.json]
id: paco/olive-tree-detector

properties:
  mlm:name: olive-tree-detector
  mlm:architecture: YOLOv8
  mlm:tasks: [object-detection]           # vocabulario de MLM: regression, classification,
                                          # segmentation, object-detection, downscaling…
  mlm:framework: onnxruntime

  mlm:input:
    - name: image
      bands: [red, green, blue]           # common names de STAC
      input: { shape: [-1, 3, 1024, 1024], dim_order: [batch, bands, height, width], data_type: float32 }
      value_scaling:                      # en vez de "normalize: imagenet", los números explícitos
        - { type: z-score, mean: 123.7, stddev: 58.4 }
        - { type: z-score, mean: 116.3, stddev: 57.1 }
        - { type: z-score, mean: 103.5, stddev: 57.4 }
      resize_type: interpolation-linear

  mlm:output:
    - name: trees
      tasks: [object-detection]
      result: { shape: [-1, 6], dim_order: [batch, box], data_type: float32 }
      variables: [agrotwin:plants]        # id del catálogo (§3.1)

  # Lo que MLM no tiene
  agrotwin:catalog: agrotwin-vars@1.0.0   # versión del catálogo con la que se entrenó
  agrotwin:res: 0.03 m                    # resolución de entrenamiento (UCUM)
  agrotwin:tiling: { patch: 1024, overlap: 128, merge: nms }
  agrotwin:valid_for:
    crop: [OLVEU]                         # EPPO
    region: [ES, PT, IT]                  # ISO 3166-1
    res_range: [0.01 m, 0.10 m]
  agrotwin:metrics: { f1: 0.94, dataset: olivar-andalucia-2025 }

  license: CC-BY-4.0                      # SPDX
```

En las entradas que no son bandas (series de sensores, ET0…) se usa `variables:` con los ids del catálogo, igual que en la salida. Un modelo entrenado con `cf:volume_fraction_of_condensed_water_in_soil` acepta cualquier fuente que lo dé, sea Finquet, otra sonda o un producto satelital, sin adaptadores por proveedor.

### 7.2 Usar un modelo

```python
from agrotwin import model

detector = model("hf://paco/olive-tree-detector")
gd.plants = detector(gd.drone.rgb)

water = model("hf://paco/water-net")
gd.pred = water(soil=gd.finquet.soil_moisture, et0=gd.aemet.et0, ndvi=gd.sentinel2.ndvi)
```

Con la tarjeta, el sistema hace solo: resample a la resolución de entrenamiento, selección y orden de bandas, escalado y normalización, tiling con solape, batching (también en GPU), unión de resultados (NMS, mosaico…) y conversión a la variable de salida.

Antes de ejecutar, valida contra tus datos:

```
⚠ olive-tree-detector: entrenado a 0.03 m, tu vuelo es 0.08 m (dentro de rango, se reescala).
✖ olive-tree-detector: valid_for.crop = [OLVEU] (olivo) y tu gemelo es crop=VITVI (vid). Usa force=True para ignorarlo.
```

### 7.3 Adaptadores por tarea, no por modelo

No hace falta un adaptador por modelo, sino **uno por tipo de tarea**:

| `task` | Entrada | Salida | Paralelización |
|---|---|---|---|
| `pixel_regression` | cubo de bandas/variables por píxel | raster continuo | pointwise |
| `pixel_classification` | idem | raster categórico | pointwise |
| `segmentation` | parches de imagen | raster categórico | focal (patch + overlap) |
| `detection` | parches de imagen | puntos / cajas | focal + NMS |
| `timeseries` | serie por píxel o por punto | serie / valor | temporal |
| `point_regression` | variables en puntos | valores en puntos | pointwise sobre tabla |
| `network_simulation` | red + demandas o programa de riego | layers sobre nodos y tramos (presión, caudal) | network (red entera; paralelo entre escenarios) |

```python
from agrotwin.models import TaskAdapter

class DetectionAdapter(TaskAdapter):
    task = "detection"
    def prepare(self, card, inputs) -> Batches: ...   # resample, normaliza, trocea
    def infer(self, runtime, batch) -> Raw: ...       # llama a onnx/torch/...
    def merge(self, card, raws) -> Layer: ...         # NMS, unir tiles, a puntos
```

### 7.4 Buscar, envolver, entrenar y publicar

```python
from agrotwin import models, train

# Buscar
models.search(output="plants", crop="olive")
models.search(output="om", inputs_available=gd.layers())   # qué puedo usar con lo que ya tengo

# Envolver un modelo existente que no tiene tarjeta (Prithvi, TerraTorch, sklearn...)
prithvi = model.wrap(
    "hf://ibm-nasa-geospatial/Prithvi-EO-2.0-300M",
    task="segmentation",
    inputs={"hls": gd.sentinel2.bands(["B02", "B03", "B04", "B8A", "B11", "B12"])},
    output="crop_type",
)

# Entrenar: la tarjeta se genera sola a partir de las layers usadas
m = train(
    target=gd.lab.om,                                   # puntos con analíticas
    inputs=[gd.sentinel1.vv, gd.sentinel2.ndvi.by(time="season"), gd.dem.slope],
    algo="lightgbm",
    cv="spatial",                                       # validación cruzada espacial (bloques)
)
m.report()            # R², RMSE, importancia de variables, mapa de residuos
gd.om = m(gd.sentinel1.vv, gd.sentinel2.ndvi.by(time="season"), gd.dem.slope)

m.push("hf://paco/om-olivar-andalucia")                 # publicar con su tarjeta
```

---

## 8. Salidas y disparadores

### 8.1 Salidas

Todas las salidas siguen la misma forma: `layer.output(formato, uri, **opciones)`.

```python
gd.balance.by("parcel").output("geojson", "file://balance.geojson")
gd.om.output("cog", "s3://finquet/om_2026.tif")
gd.n_dose.output("isoxml", "file://rx_n.zip", product="UAN-32", machine="abonadora_01")
gd.plants.by("parcel").output("csv", "file://plantas.csv")
gd.balance.today().by("sector").output("modbus", "192.168.1.50:4001", scale=10)
gd.etc.by("parcel", "day").output("http", "https://api.finquet.es/etc", method="POST")
gd.balance.output("ngsi-ld", "http://orion:1026", entity_type="AgriParcel")
```

Cada salida escribe los metadatos estándar de la variable (§3.2): `standard_name` y `cell_methods` de CF en NetCDF/Zarr/COG, `unitCode` UN/CEFACT y `@context` generado en NGSI-LD, DDI de ISOBUS en ISOXML.

Para crear un formato de salida nuevo se implementa `Sink.write(data, uri, **opts)`.

### 8.2 Disparadores

```python
gd.on(gd.balance.by("sector") < 20).output("modbus", "192.168.1.50:4001", value=1)
gd.every("monday 07:00").output(gd.etc.by("parcel", "week"), "geojson", "s3://informes/")
gd.on_new("sentinel2").output(gd.ndvi.by("parcel"), "http", "https://api.finquet.es/ndvi")
```

---

## 9. El GemeloDigital

### 9.1 Qué guarda

```python
class GemeloDigital:
    name: str
    area: Area                 # contorno, parcelas, sectores, zonas
    period: Period
    crop: str | dict           # por parcela si hace falta
    connectors: dict           # fuentes conectadas (credenciales en un keystore, no en el YAML)
    layers: dict[str, Layer]   # layers con nombre (gd.kc, gd.etc...)
    outputs: list              # salidas y disparadores
    state: Store               # caché y valores calculados (estado vivo)
```

### 9.2 Estado vivo

```python
gd.run(every="1h")                   # refresca fuentes y recalcula solo lo afectado
gd.balance.now()
gd.balance.at("2026-07-15")
gd.balance.by("parcel").history().plot()
```

### 9.3 Escenarios

```python
sin_riego = gd.scenario(irrigation=0)
mas_n     = gd.scenario(n_dose=gd.n_dose * 1.2)
otro_kc   = gd.scenario(kc=gd.define_lookup("kc_fenologico", ...))

sin_riego.balance.by("parcel").compare(gd.balance)
```

Un escenario es una copia ligera del gemelo con algunas layers sustituidas. Comparte la caché de todo lo que no cambia.

### 9.4 Guardar y reutilizar

```python
gd.save("olivar.twin.yaml")
gd2 = GemeloDigital.load("olivar.twin.yaml", area="olivar_sur.geojson")   # plantilla en otra finca
```

```yaml
# olivar.twin.yaml  (Twin IR: lista de nodos, ver ir/twin.schema.json)
ir: agrotwin/1
catalog: 0.1.0
area: file://finca.geojson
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
  - { id: out_geojson,   op: geojson/write@1, inputs: [balance], params: { by: [parcel], uri: "file://balance.geojson" } }
  - id: out_valve
    op: modbus/write@1
    inputs: [balance]
    params: { when: "balance.by('sector') < 20", uri: "192.168.1.50:4001", value: 1 }
```

Cada nodo es `{id, op@versión, inputs, params}`; el `spec` (unidades, resolución, frecuencia…) lo devuelve el motor, no se escribe. Las fórmulas en texto (`core/expr`) son las mismas que se escriben en Python (`gd.etc = gd.kc * gd.aemet.et0`): los SDKs y el editor construyen estos nodos con `graph.add`, y por eso producen el mismo fichero. Otro ejemplo completo, el caso 11.1, está en [`ir/examples/water_balance.twin.yaml`](ir/examples/water_balance.twin.yaml).

### 9.5 Editor visual (estilo Node-RED para GIS)

- Cada nodo es un conector, una regla, un modelo o una salida.
- Cada puerto tiene el **color de su variable**: solo se conecta `ndvi` con un puerto que acepte `ndvi`.
- Si la resolución o la frecuencia no cuadran, aparece en el cable un **adaptador automático** (⟶ interpolar, ⟶ sumar, ⟶ broadcast) que se puede abrir y cambiar.
- Lo que se dibuja es exactamente lo que devuelve `explain()` y lo que se guarda en el `.twin.yaml`.

---

## 10. Agentes

Para que un agente lo use bien, todo tiene que ser **descriptible, validable y simulable antes de ejecutar**.

### 10.1 Todo se autodescribe

```python
gd.describe()
gd.sentinel2.describe()
gd.balance.describe()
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

### 10.2 Plan antes de ejecutar

```python
gd.plan(gd.balance.by("parcel", "week"))
```

```
Plan: balance · 2026-01-01 → 2026-09-30 · 42 ha · 10 m
  descargar  sentinel2.ndvi   38 escenas (12 en caché)   ~180 MB
  descargar  aemet.et0        273 días                   ~40 KB
  calcular   kc → etc → balance   (fusionado, 1 pasada)
  agregar    by parcel, week
  coste estimado: 25 s · 0 € · 4 tiles × 9 bloques temporales
  avisos: 3 escenas con nubes > 20 % descartadas
```

### 10.3 Errores que dicen cómo arreglarse

```json
{
  "error": "UnitMismatch",
  "where": "finquet.soil_moisture - etc",
  "detail": "m3/m3 vs mm",
  "fix": ["finquet.soil_moisture.to('mm', depth='60cm')"]
}
```

### 10.4 Herramientas (MCP)

```python
gd.serve_mcp()
```

| Tool | Qué hace |
|---|---|
| `search(kind, query)` | busca conectores, variables y modelos |
| `describe(id)` | schema o tarjeta de cualquier cosa |
| `define(name, formula)` | crea una layer (valida, no ejecuta) |
| `plan(expr)` | qué haría y cuánto costaría |
| `get(expr, by, when)` | ejecuta y devuelve datos |
| `output(expr, format, uri)` | envía resultados |
| `scenario(changes)` | "¿y si…?" |

Ejemplo de conversación:

> *"¿Qué parcela tiene más déficit esta semana y cuánto habría que regar?"*
>
> → `get("balance", by="parcel", when="last 7d")` → `get("etc - rain", by="parcel", when="next 7d")` → respuesta

---

## 11. Ejemplos completos

### 11.1 Balance de agua con AEMET + Sentinel-2 en una finca

```python
from agrotwin import GemeloDigital

gd = GemeloDigital("Olivar Norte", area="finca.geojson", period="2026", crop="olive")
gd.connect("aemet", api_key=AEMET_KEY)
gd.connect("sentinel2", api_key=CDSE_KEY)
gd.connect("file", "mapa_suelo.tif", as_="soil", variable="taw")     # 30 m, mm/m
gd.connect("file", "riegos.csv", as_="riego", variable="irrigation", time="fecha")

gd.kc  = 1.44 * gd.sentinel2.ndvi(cloud_max=20) - 0.1
gd.etc = gd.kc * gd.aemet.et0

gd.depletion = water_balance(                      # @layerfn(kind="temporal") de §6.3
    etc=gd.etc,
    rain=gd.aemet.rain,
    irrigation=gd.riego.irrigation,
    taw=gd.soil.taw * 0.6,                         # profundidad radicular 0.6 m
)

gd.depletion.by("parcel").plot()
gd.depletion.by("parcel", "week").output("geojson", "file://agotamiento.geojson")
```

Qué hace el sistema por debajo:

- Sentinel-2: 10 m, ~5 días → interpolado a diario.
- AEMET: punto, diario → broadcast a la rejilla de 10 m.
- Suelo: 30 m, estático → bilinear a 10 m.
- Riegos: tabla por sector y fecha → rasterizada por sector.
- `water_balance` es temporal, así que se reorganiza en tiles pequeños con toda la serie.

### 11.2 Dron: contar plantas

```python
gd.connect("file", "vuelo_2026-09-12.tif", as_="drone", variable="rgb")    # 3 cm

gd.plants = model("hf://paco/olive-tree-detector")(gd.drone.rgb)

gd.plants.by("parcel").output("csv", "file://plantas.csv")     # suma (extensive)
gd.plant_density = gd.plants.by(space="10m")                   # plantas por píxel de 10 m
gd.plants.output("geojson", "file://plantas.geojson")
```

### 11.3 Mapa de fertilización con NDVI + cosecha

```python
from agrotwin.ops import management_zones

gd.connect("yield_monitor", "cosecha_2025.shp", as_="cosecha")
gd.connect("file", "analiticas.csv", as_="lab", x="lon", y="lat", crs=4326)

gd.yield_map = gd.cosecha.yield_.clean(outliers="iqr", headland="15m").interpolate("kriging")
gd.ndvi_max  = gd.sentinel2.ndvi.by(time="season", stat="max")

gd.zones = management_zones(gd.ndvi_max, gd.yield_map, n=3)          # kind="global"

gd.n_dose = model("agrotwin/n-balance")(
    zones=gd.zones,
    target_yield=gd.yield_map.by(gd.zones, stat="p75"),
    soil_n=gd.lab.n_min,
    crop="olive",
)

gd.n_dose.output("isoxml", "file://rx_n_2026.zip", product="UAN-32", machine="abonadora_01")
gd.n_dose.output("shapefile", "file://rx_n_2026.shp")
```

### 11.4 IA: predecir analíticas de suelo desde satélite

```python
from agrotwin import train

gd.connect("sentinel1", api_key=CDSE_KEY)
gd.connect("dem")

features = [
    gd.sentinel1.vv.by(time="season", stat="median"),
    gd.sentinel1.vh.by(time="season", stat="median"),
    gd.sentinel2.bands("all").by(time="season", stat="median"),
    gd.sentinel2.ndvi.by(time="season", stat=["mean", "std"]),
    gd.dem.slope,
    gd.dem.twi,
]

m = train(target=gd.lab.om, inputs=features, algo="lightgbm", cv="spatial")
m.report()
# R² = 0.61 · RMSE = 0.32 % · top: ndvi_mean, twi, B11, vv

gd.om = m(*features)                       # mapa continuo de materia orgánica
gd.om_unc = m.uncertainty(*features)       # mapa de incertidumbre

gd.om.output("cog", "file://om_2026.tif")
m.push("hf://paco/om-olivar-andalucia")
```

### 11.5 NDVI + red de riego (EPANET): del cultivo a la red y vuelta

El NDVI **no se conecta directamente** con EPANET. Se relacionan a través de dos puentes físicos: **el agua que necesita la planta** y **el área que riega cada elemento de la red**.

```
NDVI (píxel 10 m)
  │  el cultivo está más o menos desarrollado
  ▼
Kc  →  ETc = Kc · ET0          mm/día por píxel = litros/m²/día
  │
  │  PUENTE 1: ¿qué superficie riega cada emisor o sector?   (.on / .by)
  ▼
Necesidad por emisor/sector    litros/día
  │
  │  PUENTE 2: no se fija un caudal, se abren válvulas X horas
  ▼
Programa de riego              sector 3: abrir 9 h
  │
  ▼
EPANET                         con esas válvulas abiertas, ¿qué presión y caudal hay en cada punto?
  │
  ▼
Caudal real por emisor         depende de la presión (q = C·Pˣ)
  │
  │  PUENTE 1 al revés: repartir ese caudal sobre su superficie
  ▼
Riego aplicado (raster)        mm/día por píxel → vuelve al balance de agua
```

**Con números.** Olivar en goteo, laterales cada 7 m y emisores de 4 l/h cada 1 m, así que **cada emisor riega 7 m²**:

| Paso | Cálculo | Resultado |
|---|---|---|
| NDVI del píxel | Sentinel-2 | 0,60 |
| Kc | 1,44 · 0,60 − 0,1 | 0,76 |
| ETc | 0,76 · 6 mm (ET0 de SIAR) | 4,6 mm/día = 4,6 l/m²/día |
| Necesidad bruta | 4,6 / 0,9 de eficiencia | 5,1 l/m²/día |
| **Puente 1**: por emisor | 5,1 l/m² · 7 m² | **36 l/día por emisor** |
| **Puente 2**: tiempo de riego | 36 l / 4 l/h | **9 h de riego** en ese sector |

EPANET simula "abro el sector 3 durante 9 h (a la vez que el 4 y el 5)" y devuelve, por ejemplo:

- Emisor al principio del lateral: 1,2 bar → 4,1 l/h.
- Emisor al final, cuesta arriba: 0,6 bar → 2,9 l/h → **aplica un 30 % menos de lo que pedía el NDVI**.

Al repartir el caudal real sobre sus 7 m² y llevarlo al raster, el balance de agua muestra que esa zona se queda corta. Se puede contrastar con el NDVI de las semanas siguientes.

```python
from agrotwin import GemeloDigital, model

gd = GemeloDigital("Olivar Norte", area="finca.geojson", period="2026", crop="olive")
gd.connect("siar", station="auto")
gd.connect("sentinel2", api_key=CDSE_KEY)
gd.connect("dem")

# La red como dominio (generada o importada)
gd.red = gd.generate("drip_network", hydrant=(345120, 4189300),
                     lateral_spacing="7m", emitter_spacing="1m", emitter_q="4l/h")
gd.red.elevation = gd.dem.elevation.on(gd.red.nodes)              # Grid → nodos (muestreo)

# 1. Agronomía: necesidad por píxel
gd.etc = (1.44 * gd.sentinel2.ndvi - 0.1) * gd.siar.et0           # mm/día

# Puente 1: de píxeles a sectores (suma sobre su área: mm·m² → litros)
gd.necesidad = (gd.etc / 0.9).by(gd.red.sectors)                  # litros/día por sector

# Puente 2: de litros a horas de válvula abierta
gd.programa = gd.necesidad / gd.red.sectors.caudal_nominal        # horas por sector

# 2. Hidráulica: EPANET es un modelo más (task: network_simulation)
gd.presion = sim.pressure                                         # Layer sobre Network.nodes
gd.caudal_emisor = sim.emitter_flow                               # l/h real por emisor

# 3. De vuelta: caudal real por emisor → mm sobre su superficie
gd.riego_real = (gd.caudal_emisor * gd.programa).on(gd.grid)      # mm/día por píxel

# 4. Cerrar el balance con el riego real, no con el teórico
gd.depletion = water_balance(etc=gd.etc, rain=gd.siar.rain,
                             irrigation=gd.riego_real, taw=gd.soil.taw * 0.6)

# Análisis y salidas
gd.presion.by("sector").min()                                     # Network → Polygons
gd.presion.along(gd.red.path("H-01", "E-0841")).plot()            # perfil de presiones
gd.scenario(emitter_clogging=0.15).riego_real.by("sector") \
    .compare(gd.riego_real.by("sector"))                          # ¿qué pasa si se obtura un 15 %?
gd.on(gd.presion.by("sector").min() < 1.0).output("modbus", "192.168.1.50:4002", value=0)
gd.presion.output("geojson", "file://presiones.geojson")
```

Las dos direcciones de la relación:

1. **Agronomía → hidráulica (cuánto y cuánto tiempo).** El NDVI decide la necesidad, la necesidad decide el tiempo de riego por sector, y EPANET comprueba si la red puede darlo.
2. **Hidráulica → agronomía (cuánto ha llegado de verdad).** EPANET dice cuánta agua sale de cada emisor, y eso vuelve al terreno en mm. Así se ve dónde la red no es uniforme y qué impacto tiene en el cultivo.

### 11.6 Otros dominios en acción

```python
# Dosis realmente aplicada por la abonadora (Tracks → Grid) frente a la prescrita
gd.connect("isobus", "tareas_2026-03.zip", as_="abonadora")
gd.dosis_real = gd.abonadora.rate.on(gd.grid, width="24m")
(gd.dosis_real - gd.n_dose).by("zone").plot()

# Volumen de copa desde LiDAR de dron (PointCloud → Points por árbol)
gd.connect("file", "vuelo_lidar.laz", as_="lidar")
gd.volumen_copa = gd.lidar.canopy_volume.on(gd.plants)          # un valor por árbol

# Humedad por profundidad (dimensión depth)
gd.finquet.soil_moisture.by(depth="0-60cm").to("mm")

# Programar riego en las horas baratas (Scalar en el tiempo)
gd.connect("ree", as_="luz")                                    # tarifa eléctrica horaria
gd.programa_optimo = optimize_schedule(gd.programa, cost=gd.luz.price, network=gd.red)
```

---

## 12. Arquitectura interna

### 12.1 Visión general

```
   SDKs: Python · JS · Rust · CLI · MCP · editor web   (solo azúcar sintáctico)
                                   │
                                   ▼
        Twin IR: grafo lazy de layers (DAG: conector · regla · modelo · salida)
                                   │
                                   ▼
          Motor (Rust): catálogo · unidades · inferencia de spec · explain
                                   │
                                   ▼
          Optimizador  ──  pushdown · fusión · subexpresiones comunes · grid de trabajo
                                   │
                                   ▼
          Plan físico  ──  tareas = (nodo, tile espacial, bloque temporal)
                                   │
                    ┌──────────────┼──────────────────┐
                    ▼              ▼                  ▼
                 threads       procesos         Dask / Ray / GPU
                    │              │                  │
                    └───────► caché por contenido ◄───┘
                           (Zarr · COG · GeoParquet)
```

Es el mismo patrón que una base de datos: **consulta → plan lógico → optimización → plan físico → ejecución**.

**La API es el IR, no una librería.** Toda la semántica (unidades, alineación, validación, optimización) vive en un único motor en Rust. Los SDKs solo construyen el grafo, así que añadir JS, Rust u otro lenguaje no duplica lógica. Detalle en [§12.8](#128-motor-independiente-del-lenguaje) y [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

### 12.2 El grafo

Cada `Layer` es un nodo de un DAG. En el IR un nodo es solo `{id, op, inputs, params}`; el motor le añade el `spec`, el `kind` y la clave:

```rust
struct Node {
    op: OpId,                   // "sentinel2/ndvi@1", "core/mul@1", "core/expr@1", "hf/water-net@1"
    inputs: Vec<NodeRef>,
    params: Params,
    spec: LayerSpec,            // variable, units, domain, res, freq, crs, resample (inferido)
    kind: Kind,                 // pointwise | focal | temporal | zonal | global | network | source | sink
}

impl Node {
    fn key(&self) -> Hash {     // hash estable → clave de caché
        blake3(&self.op, &self.params, self.inputs.iter().map(|i| i.key()))
    }
}
```

Al crear el nodo (`graph.add`, que cada SDK llama en el momento) se hace la **inferencia de spec**: unidades del resultado (`mm/d · 1 = mm/d`), resolución y frecuencia de trabajo y validación de compatibilidad. Los errores de unidades salen aquí, antes de descargar nada.

### 12.3 Tipos de nodo y cómo se paralelizan

| `kind` | Ejemplo | Cómo se trocea |
|---|---|---|
| `source` | `sentinel2.ndvi` | por escena × tile (lectura parcial de COG) |
| `pointwise` | `kc * et0` | cualquier tile × bloque de tiempo, totalmente en paralelo |
| `focal(halo)` | pendiente, CNN | tiles con solape (halo) que se recorta al final |
| `temporal` | balance acumulado, LSTM | rechunk: tiles espaciales pequeños con toda la serie |
| `zonal` | `by("parcel")` | map (parcial por tile) → reduce (combinar) |
| `global` | kriging, k-means | muestreo → ajuste global → aplicación pointwise por tiles |
| `network` | EPANET, upstream/downstream | la red entera de una vez; en paralelo entre escenarios, fincas o pasos de tiempo independientes |
| `sink` | `output(...)` | escritura por tile (COG/Zarr) o al final (GeoJSON) |

### 12.4 El optimizador

Reglas de reescritura sobre el DAG:

1. **Pushdown espacial**: recortar al contorno (bbox + máscara) en la propia lectura.
2. **Pushdown de bandas y fechas**: pedir solo las bandas que usa la fórmula y solo las fechas del periodo (más el margen que necesite la interpolación).
3. **Pushdown de agregación**: si la salida es `by("parcel")` y todo es `pointwise` + `intensive`, a veces se puede agregar antes y calcular sobre muchos menos valores.
4. **Fusión**: una cadena de nodos `pointwise` (`1.44*ndvi - 0.1`, luego `* et0`, luego `- rain`) se compila en **un único kernel** (al principio numexpr desde el plugin Python; después, nativo en Rust). Una pasada por bloque y sin arrays intermedios.
5. **Subexpresiones comunes**: nodos con la misma `key` se calculan una vez.
6. **Elección del grid de trabajo**: la resolución mínima que satisface la salida.
7. **Inserción de adaptadores**: resample, reproyección, conversión de unidades y broadcast punto→grid, como nodos explícitos (son los que muestra `explain()`).

### 12.5 Tiles y grid global

- Se usa un **grid global fijo** por CRS (origen y tamaño de tile constantes, p. ej. 512×512 px a 10 m en UTM).
- Cada tarea es `(node.key, tile_id, time_block)`.
- Como el grid es fijo, fincas vecinas, escenarios y plantillas **comparten tiles en caché**.

### 12.6 Caché por contenido y recálculo incremental

- Clave: `hash(nodo + entradas) + tile + bloque temporal`.
- Almacenamiento: **Zarr** para cubos raster-tiempo, **COG** para salidas raster y **GeoParquet** para puntos y vectores.
- **Incremental**: si llega una escena nueva de Sentinel-2, solo se invalidan las tareas cuyo bloque temporal la incluye, y su propagación aguas abajo. El resto sale de caché.
- Escenarios: solo se recalculan los nodos que dependen de la layer sustituida.

### 12.7 Ejecutores

```python
gd.compute(gd.balance, executor="local")                 # threads (GDAL/numpy sueltan el GIL)
gd.compute(gd.balance, executor="processes:8")
gd.compute(gd.balance, executor="dask://scheduler:8786")
gd.compute(gd.plants,  executor="gpu", batch=16)         # batching automático de modelos

GemeloDigital.batch(["finca1.geojson", "finca2.geojson"], template="olivar.twin.yaml") \
    .compute("balance", executor="ray://cluster")        # paralelismo entre gemelos
```

El ejecutor solo recibe una lista de tareas con dependencias, así que es intercambiable.

### 12.8 Motor independiente del lenguaje

Para poder conectar Python, JS, Rust u otro lenguaje sin reescribir nada, el sistema se parte en cuatro contratos:

| Contrato | Qué es | Formato |
|---|---|---|
| **Twin IR** | el grafo: nodos `{id, op@versión, inputs, params}` | protobuf + JSON Schema; el `.twin.yaml` es su serialización |
| **API del motor** | `session.open`, `graph.add`, `explain`, `plan`, `run`, `describe`, `plugins.register`, `cache.invalidate` | igual en todos los bindings (PyO3, napi-rs, WASM, gRPC) |
| **Plugins** | `Operator { manifest, infer, compute }`; conector, modelo y salida son casos particulares | runtime nativo Rust, in-process (Python/JS), componente WASM o remoto |
| **Datos** | chunks `(datos, spec, tile, time_block)` | Arrow/GeoArrow para tablas y vector, DLPack para ndarrays, sin copias |

Reglas:

- **Toda la semántica vive en el motor.** Un SDK nunca infiere unidades ni valida por su cuenta.
- **Portabilidad declarada.** Cada plugin declara lo que necesita (`requires: python>=3.11`). Un gemelo con una `@layerfn` de Python abierto desde JS falla en `plan()` con un `fix`, no a mitad de ejecución. El camino portable por defecto son las reglas en texto y los modelos ONNX.
- **Paridad comprobada.** Una suite común (`tests/conformance/`: IR + entradas + salida esperada) que pasan todos los bindings en CI.

Más detalle en [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## 13. Pila tecnológica y lenguajes

### 13.1 Principio

**No reescribir el núcleo geoespacial.** La reproyección, las herramientas raster y las vectoriales ya existen en C/C++ (GDAL, PROJ, GEOS), llevan décadas optimizándose y son la base de QGIS, PostGIS, rasterio o GeoPandas.

Lo propio es la **orquestación**: IR, grafo, optimizador, planificador, caché y fusión de expresiones.

```
┌─────────────────────────────────────────────────────────────┐
│  SDKs: Python · JS · Rust · CLI · MCP · editor web          │  ← usuario / agente
├─────────────────────────────────────────────────────────────┤
│  Twin IR (protobuf / JSON Schema, .twin.yaml)               │  ← contrato común
├─────────────────────────────────────────────────────────────┤
│  Motor propio en Rust desde la fase 1: catálogo, unidades,  │  ← código propio
│  inferencia, optimizador, planificador, caché, scheduler    │
├─────────────────────────────────────────────────────────────┤
│  Plugins / kernels: Rust nativo · Python (xarray, numexpr,  │  ← al principio Python,
│  torch) · WASM · remotos                                    │    luego Rust lo caliente
├─────────────────────────────────────────────────────────────┤
│  Motores existentes (C/C++)                                 │  ← no reescribir
│  GDAL · PROJ · GEOS · Arrow/GeoArrow · DuckDB spatial       │
└─────────────────────────────────────────────────────────────┘
```

### 13.2 Qué usar para cada cosa

| Tarea | Motor | Desde Python |
|---|---|---|
| Reproyección | PROJ (C++) | `pyproj` |
| Warp / resampling raster | GDAL (C++) | `rasterio`, `odc-geo`, `rioxarray` |
| Lectura COG / STAC | GDAL + HTTP range requests | `rasterio`, `odc-stac`, `pystac-client` |
| Cubos raster-tiempo | Zarr | `xarray`, `zarr` |
| Geometría vectorial | GEOS (C++) | `shapely 2` (vectorizado), `geopandas` |
| Vector en columnas | Arrow / GeoArrow | `pyarrow`, `geoarrow`, GeoParquet |
| SQL espacial | DuckDB spatial | `duckdb` |
| Zonal stats / rasterizar | `exactextract`, GDAL | `exactextract`, `rasterio.features` |
| Interpolación (kriging, IDW) | — | `pykrige`, `scipy`, `gstools` |
| Fórmulas por píxel | numexpr / LLVM | `numexpr`, `numba`, `jax` |
| Unidades | UCUM en el motor (Rust) | expuesto por el binding |
| Modelos | ONNX Runtime, PyTorch | `onnxruntime`, `torch`, `lightgbm`, `huggingface_hub` |
| GPU | CUDA | `cupy`, RAPIDS `cuspatial` |
| Paralelismo | — | `dask`, `ray` o scheduler propio |

### 13.3 Por qué Rust (y no C/C++) para la parte propia

- **Concurrencia segura**: el planificador de tiles es muy paralelo, y Rust evita en compilación los errores de memoria y las condiciones de carrera.
- **Ecosistema**: `arrow-rs`, `DataFusion`, `Polars`, `zarrs`, `geo` y `rstar` (GeoRust), `rayon`, y bindings de `gdal` y `proj`.
- **Integración**: con **PyO3 + maturin** se compila un módulo que se importa como un paquete Python normal (así lo hacen Polars, Ruff o pydantic-core).
- **WebAssembly**: el mismo núcleo puede compilarse para el navegador (editor de nodos) o el móvil.

Qué es Rust **desde el principio**: el plano de control (IR, catálogo, unidades, inferencia, optimizador, planificador, claves de caché). Es lógica pura y pequeña, y es lo que tienen que compartir todos los lenguajes.

Qué pasa a Rust **solo después de medir** (empieza como plugin Python):

1. Fusión de expresiones: compilar el subgrafo pointwise a un kernel.
2. Lectura y alineación raster que hoy hace rasterio/xarray.
3. Operadores temporales por píxel (balance hídrico acumulado sobre millones de píxeles).
4. Índices espaciales de muchos puntos (`rstar`) para sensores, plantas y monitor de cosecha.

---

## 14. Estructura del paquete

El motor y los contratos son neutros; Python es un binding más (ver [§12.8](#128-motor-independiente-del-lenguaje)).

```
agrotwin/
├── README.md
├── docs/                         # ARCHITECTURE.md, ROADMAP.md, EXAMPLES.md, SHARING.md
├── ir/                           # Twin IR: protobuf + JSON Schema (fuente de verdad)
│   ├── twin.proto
│   └── twin.schema.json
├── catalog/
│   ├── variables.yaml            # índice: alias → id estándar (CF, ICASA, AGROVOC…), UCUM, cell_methods
│   ├── variables.schema.json     # JSON Schema del catálogo (validación en CI)
│   ├── crops.yaml                # alias de cultivo → EPPO
│   └── context.jsonld            # generado desde variables.yaml (no se edita a mano)
├── engine/                       # crate Rust: toda la semántica
│   ├── Cargo.toml
│   └── src/
│       ├── session.rs            # API del motor: open, add, explain, plan, run, describe
│       ├── catalog.rs            # carga de variables.yaml, reglas space/time
│       ├── units.rs              # UCUM
│       ├── expr.rs               # parser de fórmulas en texto → AST seguro
│       ├── graph/                # node, kinds, keys (hash), infer (spec), explain
│       ├── domains/              # grid, points, lines, polygons, network, tracks, pointcloud, scalar
│       ├── transfer.rs           # .on(): reglas de cambio de dominio
│       ├── optimizer/            # pushdown, fusion, cse, adapters (resample, reproyección, broadcast)
│       ├── planner/              # grid global, tiles, tareas (node, tile, time_block), coste
│       ├── cache/                # Zarr / COG / GeoParquet por clave, invalidación incremental
│       ├── scheduler/            # ejecutor local (rayon/tokio), protocolo de tareas remotas
│       ├── models/               # tarjeta twin-model.yaml (STAC MLM), adaptadores por task
│       └── plugins/              # trait Operator, manifest, runtimes (native, inproc, wasm, remote)
├── plugins/
│   ├── core/                     # Rust: aritmética, where/clip, índices (ndvi, ndre…), FAO-56
│   ├── onnx/                     # Rust: modelos ONNX (ort)
│   ├── sinks/                    # Rust: geojson, cog, csv, isoxml, modbus, http, ngsi_ld
│   └── python/                   # plugins in-process iniciales
│       ├── connectors/           # sentinel1, sentinel2, aemet, siar, finquet, dem, file, yield_monitor
│       ├── interpolate.py        # idw, kriging
│       └── zones.py              # management_zones
├── bindings/
│   ├── python/                   # paquete `agrotwin` (PyO3 + maturin)
│   │   ├── pyproject.toml
│   │   └── agrotwin/
│   │       ├── __init__.py       # GemeloDigital, Layer, model, train, layerfn, v
│   │       ├── twin.py           # GemeloDigital: azúcar sobre Session
│   │       ├── layer.py          # Layer: operadores → graph.add
│   │       ├── layerfn.py        # @layerfn → plugin in-process
│   │       ├── connector.py      # Connector, connector(), spec(), Option, ApiKey
│   │       ├── train.py          # train(), cv espacial, push() (exporta ONNX + tarjeta)
│   │       ├── executors.py      # dask://, ray://
│   │       └── interop.py        # Arrow / DLPack ⇄ xarray, geopandas
│   ├── js/                       # napi-rs (Node)
│   └── wasm/                     # wasm-bindgen (navegador: validación, explain, plan)
├── server/                       # opcional: IR por HTTP/gRPC, resultados por Arrow Flight
├── cli/                          # agrotwin search · info · run · publish · review · mcp (MCP local)
├── .github/workflows/index.yml   # índice nocturno del catálogo (HF → index.parquet → Pages)
├── web/                          # editor de nodos (lee/escribe .twin.yaml)
├── tests/
│   └── conformance/              # IR + entradas + salida esperada, común a todos los bindings
└── examples/
    ├── 01_balance_agua.py
    ├── 02_conteo_plantas.py
    ├── 03_fertilizacion.py
    ├── 04_analiticas_ia.py
    └── 05_ndvi_epanet.py
```

---

## 15. Hoja de ruta

Cada fase termina con un caso real funcionando. El plano de control es Rust desde la fase 1; lo que empieza en Python son los kernels pesados, como plugins. Detalle en [docs/ROADMAP.md](docs/ROADMAP.md).

| Fase | Objetivo | Contenido |
|---|---|---|
| **0 · Vocabulario y contrato** | Que todo hable el mismo idioma | `variables.yaml` como índice sobre CF / STAC / ISOBUS DDI / EPPO / UCUM, con `cell_methods`, partiendo de los alias de Finquet; mapeos verificados uno a uno, `@context` JSON-LD generado. **Twin IR v0** y esqueleto de la suite de conformidad |
| **1 · Motor mínimo + Python** | Validar el modelo de layers con el motor real | `engine/` en Rust (catálogo, UCUM, inferencia, `explain`, `plan`, ejecutor local), `plugins/core`, conectores `sentinel2`/`aemet`/`file` como plugins Python, binding PyO3, salidas `geojson`/`cog`. **Caso 11.1 funcionando** |
| **2 · Modelos** | IA plug-and-play | tarjeta `twin-model.yaml` compatible con STAC MLM, plugin ONNX nativo, adaptadores `pixel`/`detection`/`points`, `train()` con CV espacial, `push()` a HF. **Casos 11.2 y 11.4** |
| **3 · Gemelo vivo** | De script a sistema | `.twin.yaml` ⇄ IR, caché por contenido, recálculo incremental, escenarios, triggers, `modbus`/`isoxml`. **Caso 11.3** |
| **4 · Compartir** | Subir, valorar y reutilizar sin servidor | flujos con firma tipada, CLI `search`/`run`/`publish`/`review`, HuggingFace como registro, catálogo estático, `agrotwin mcp` local. Ver [docs/SHARING.md](docs/SHARING.md) |
| **5 · Multilenguaje y agentes** | El mismo gemelo desde cualquier sitio | bindings JS y WASM, servidor opcional gRPC/Arrow Flight, plugins WASM, editor de nodos web. **Conformidad en Python, JS y WASM** |
| **6 · Rendimiento** | Escalar | perfilar casos reales; kernels calientes, fusión y operadores temporales a Rust; ejecutores distribuidos; GPU |

---

## 16. Qué existe ya y en qué se diferencia

| Proyecto | Qué aporta | Qué le falta respecto a agrotwin |
|---|---|---|
| [openEO](https://openeo.org/) | API estándar de procesos sobre data cubes, editor web visual, UDFs | orientado a teledetección a gran escala, sin sensores IoT, sin semántica agronómica ni actuadores |
| [FIWARE / NGSI-LD + Smart Data Models AgriFood](https://smartdatamodels.org/) | normalización de entidades IoT y agrícolas | no está pensado para rasters ni cubos multirresolución |
| [Fused.io](https://www.fused.io/) | UDFs geoespaciales serverless, agentes LLM | comercial y genérico, sin variables agronómicas ni salidas industriales |
| [GeoLibre](https://github.com/opengeos/GeoLibre), [Geoflow](https://geoflow.dev/) | editores de nodos para GIS | ETL de procesado, no un gemelo vivo |
| [TerraTorch](https://github.com/IBM/terratorch) | modelos fundacionales geoespaciales (Prithvi…) | solo modelos, sin capa de datos ni gemelo |
| [ADAPT (AgGateway)](https://adaptframework.org/) | modelo común de datos de maquinaria | intercambio de ficheros, no cálculo espacial |

Lo que aporta agrotwin es la combinación:

1. **Variables agronómicas con reglas de escala**, para que cualquier layer encaje con cualquier otra.
2. **Layers lazy con fórmulas**, de modo que el usuario escribe agronomía y no GIS.
3. **Modelos con tarjeta**, que se adaptan solos a los datos.
4. **Gemelo vivo** con salidas a campo (Modbus, ISOXML) y escenarios.
5. **Diseñado para agentes**: autodescrito, validable y con plan antes de ejecutar.

---



### 17.1 Correspondencia de piezas

|---|---|
| `Weather_Conexion` (SIAR, EAA, Open-Meteo, factory por país) | **Conectores** `siar`, `eaa`, `open_meteo` |
| `Sensors_devices` | **Conector** de sensores con variables canónicas |
| `Soils/Soil_model` (textura) | **Layer** de textura + **regla** de pedotransferencia → `taw` |
| `Irrigation_systems` (generadores de goteo y pívot) | **Dominio `Network`** generado (`gd.generate("drip_network", …)`) |
| `Epanet_lib` | **Modelo** con `task: network_simulation` |
| Programación de riego | `hydraulics/scheduling.py`: necesidad por sector → horas de riego |
| Escenarios | `gd.scenario(...)` |
| `Charts`, `Time_series_analysis` | `.history()`, `.plot()` |
| `Chat_llm` | capa de agentes (MCP) |
| Interfaz QGIS | **un frontend más**, junto al editor web |



1. **Programación con el cultivo real**: un Kc por sector a partir de NDVI en lugar de la tabla mensual.
2. **Riego y diseño según la variabilidad**: tiempos distintos por sector según vigor y suelo, y sectorización que agrupe zonas homogéneas.
3. **Cerrar el ciclo**: convertir la falta de uniformidad hidráulica (presión baja al final del lateral) en déficit agronómico medible (mm que faltan), y contrastarlo con el NDVI posterior.
4. **Escenarios combinados**: obturación, olas de calor, sectores simultáneos, tarifa eléctrica.
5. **Independencia de QGIS**: ejecutarlo en servidor, de forma programada con la previsión, e integrarlo con Finquet o con agentes.
6. **Conectores compartidos**: clima, sensores y suelo comunes con el resto de gemelos.


### 17.3 Costes y riesgos

- **Refactorizar**: la lógica de programación está mezclada con la interfaz (`guis/dock/drip_irrigation/Tab_irrigation_scheduling.py`) y unos 48 ficheros dependen de QGIS.
- **Calibración**: la relación NDVI → Kc hay que validarla por cultivo (olivo, viña, maíz). Ver, por ejemplo, Bellvert et al. (2023), *Water* 15(14):2506, doi:10.3390/w15142506.
- **Datos**: en fincas pequeñas, con nubes o con copas que no cubren el píxel (olivar en goteo), Sentinel-2 a 10 m aporta menos.

### 17.4 Camino propuesto

2. **Después**: Kc por sector a partir de NDVI como fuente opcional.
