# Arquitectura del motor

> **La API es un formato de grafo, no una librería.**
> El motor se escribe una vez (Rust) y recibe ese grafo. Python, JS, Rust, el editor web y los agentes son clientes finos que lo construyen.

Es el mismo patrón que Polars, DataFusion o Substrait: muchos frontends, un plan lógico común, un motor.

---

## 1. Capas

```
 Python (PyO3) · JS (napi-rs / WASM) · Rust (crate) · CLI · MCP · editor web
        │   solo azúcar: operadores, gd.kc = …, autocompletado, notebooks
        ▼
 ┌──────────────────────── Twin IR (versionado) ────────────────────────┐
 │  nodos: source · op · rule · model · transfer (.on) · sink           │
 │  el .twin.yaml es este IR serializado                                │
 └──────────────────────────────────────────────────────────────────────┘
        ▼
 Motor (Rust) ── plano de control
   catálogo de variables · unidades UCUM · inferencia de spec · explain
   optimizador · planificador de tiles · claves de caché · scheduler
        ▼   contrato de plugins: mismo trait, distinto runtime
 nativo Rust │ in-process (Python / JS) │ componente WASM │ remoto (gRPC + Arrow Flight)
        ▼
 Plano de datos
   Arrow / GeoArrow (tablas, vector) · DLPack (ndarrays, sin copias)
   caché: Zarr · COG · GeoParquet
```

| Capa | Qué hace | Qué **no** hace |
|---|---|---|
| SDK | construir nodos con sintaxis cómoda, mostrar resultados | inferir unidades, validar, optimizar |
| Twin IR | describir el cálculo de forma neutra y versionada | ejecutar |
| Motor | toda la semántica: validar, inferir, planificar, cachear, programar | descargar escenas o correr modelos por sí mismo (lo hacen plugins) |
| Plugins | conectores, operaciones, modelos, salidas | decidir tiles, caché o paralelismo |

**Regla de oro: toda la semántica vive en el motor.** Si cada SDK reimplementa la inferencia de unidades, habrá tres comportamientos distintos.

---

## 2. Twin IR

Un nodo es `{id, op, inputs, params}`. El `spec` (variable, unidades, dominio, res, freq, crs) **lo devuelve el motor**, nunca lo escribe el cliente.

```json
{
  "ir": "agrotwin/1",
  "catalog": "agrotwin-vars@1.0.0",
  "nodes": [
    { "id": "ndvi", "op": "sentinel2/ndvi@1",     "params": { "cloud_max": 20 } },
    { "id": "et0",  "op": "aemet/et0@1",          "params": { "station": "auto" } },
    { "id": "kc",   "op": "core/expr@1",          "inputs": ["ndvi"], "params": { "expr": "1.44 * ndvi - 0.1" } },
    { "id": "etc",  "op": "core/mul@1",           "inputs": ["kc", "et0"] },
    { "id": "out",  "op": "geojson/write@1",      "inputs": ["etc"], "params": { "by": ["parcel"], "uri": "file://etc.geojson" } }
  ]
}
```

- Las operaciones tienen **espacio de nombres y versión** (`core/mul@1`, `aemet/et0@1`). Cambiar una semántica es crear `@2`, nunca modificar `@1`.
- Se define en **protobuf + JSON Schema** (`ir/`) y de ahí se generan los tipos de cada lenguaje.
- Las fórmulas en texto (`core/expr`) las parsea el motor. Así una regla escrita en el editor web, en Python o por un agente produce exactamente el mismo grafo.

---

## 3. Superficie del motor

Ocho llamadas. Todos los bindings exponen las mismas.

```
session.open(area, period, catalog)              -> Session
graph.add(node)                                  -> { ref, spec } | Error{ code, where, detail, fix }
explain(ref)                                     -> árbol con adaptadores insertados
plan(refs)                                       -> Plan{ tareas, descargas, coste, avisos }
run(refs, executor)                              -> stream<Chunk>
describe(query)                                  -> variables, conectores, modelos (JSON Schema)
plugins.register(manifest, runtime)              -> ok | Error
cache.invalidate(source, when)                   -> nodos afectados
```

`graph.add` se llama **al crear cada nodo**, dentro del mismo proceso y de forma barata. Por eso el error de unidades salta en la línea `gd.finquet.soil_moisture - gd.etc`, en cualquier lenguaje, antes de descargar nada.

---

## 4. Plugins: un contrato, cuatro runtimes

```rust
trait Operator {
    fn manifest(&self) -> Manifest;                                   // nombre@versión, kind, puertos, params, requires
    fn infer(&self, inputs: &[LayerSpec], p: &Params) -> Result<LayerSpec>;
    fn compute(&self, task: &Task, inputs: &[Chunk]) -> Result<Chunk>; // Task = (tile, time_block)
}
// Connector = Operator sin entradas (+ search() para el plan)
// Sink      = Operator sin salida
// Model     = Operator + tarjeta STAC MLM
```

| Runtime | Para qué | Coste |
|---|---|---|
| **Nativo Rust** | operaciones core, índices, FAO-56, fusión de fórmulas, ONNX (`ort`) | ninguno |
| **In-process** (PyO3 / napi) | `@layerfn` de Python, conectores rápidos de escribir | GIL; solo corre donde exista ese runtime |
| **Componente WASM** (WIT) | reglas de terceros portables y aisladas; corren también en el navegador | sin GPU, I/O limitada |
| **Remoto** (gRPC + Arrow Flight) | PyTorch, EPANET pesado, servicios externos | latencia; escala aparte |

El motor no distingue entre ellos: ve un `Operator`. El runtime solo cambia **dónde** se ejecuta `compute`.

### Portabilidad declarada

Cada manifest declara lo que necesita (`requires: ["python>=3.11", "torch"]`). Si un gemelo con una UDF de Python se abre desde JS, falla en `plan()` con un `fix`, no a mitad de ejecución:

```json
{ "error": "RuntimeUnavailable", "where": "kc_olivo", "detail": "requiere python>=3.11",
  "fix": ["ejecutar con executor='remote://workers'", "reescribir como regla de texto (core/expr)"] }
```

Camino portable por defecto: **reglas en texto y modelos ONNX**. Python libre es la vía de escape, no la norma.

---

## 5. Plano de datos

| Qué | Formato en memoria | Entre lenguajes |
|---|---|---|
| Tablas, puntos, vector | Arrow / GeoArrow | Arrow C Data Interface (sin copias) |
| Rasters, cubos, tensores | ndarray + metadatos de tile | DLPack (numpy, torch, JAX, CuPy lo leen sin copiar) |
| Caché persistente | Zarr (cubos), COG (raster), GeoParquet (vector) | ficheros / objeto |
| Remoto | Arrow Flight | streaming por red |

Un `Chunk` es siempre `(datos, spec, tile, time_block)`.

---

## 6. Ejecutores

El planificador produce tareas `(node.key, tile_id, time_block)` con dependencias. El ejecutor solo consume esa lista, así que es intercambiable:

- `local`: pool de hilos del motor (`rayon` / `tokio`).
- `processes:N`: para aislar plugins con GIL.
- `remote://…`: workers que hablan el protocolo de tareas (pueden ser Python, Rust o lo que sea).
- `dask://`, `ray://`: adaptadores desde el binding de Python.

---

## 7. Servidor (opcional)

Por defecto todo corre en local: la CLI, el binding y `agrotwin mcp` (servidor MCP en tu máquina, con tus claves). Para compartir flujos y modelos no hace falta servidor ([SHARING.md](SHARING.md)).

Quien lo necesite puede envolver el mismo motor en un proceso: **IR por HTTP/gRPC, resultados por Arrow Flight**. Sirve para:

- ejecutar en una máquina potente desde otra,
- cualquier lenguaje sin binding propio (Go, R, Julia…).

---

## 8. Paridad entre lenguajes

`tests/conformance/*.json`: grafo IR + entradas fijas + salida esperada (con tolerancia). **Todos los bindings pasan la misma suite en CI.** Un SDK nuevo está listo cuando la pasa entera.

---

## 9. Estructura del repositorio

```
agrotwin/
├── ir/                    # protobuf + JSON Schema del Twin IR (fuente de verdad)
├── catalog/               # variables.yaml, variables.schema.json, crops.yaml, context.jsonld (neutros)
├── engine/                # crate Rust: catálogo, UCUM, inferencia, optimizador, planner, caché, scheduler
├── plugins/
│   ├── core/              # Rust: aritmética, expr, índices, FAO-56, transfer (.on)
│   ├── onnx/              # Rust: modelos ONNX
│   └── python/            # conectores y kernels iniciales (xarray, rasterio) como plugins in-process
├── bindings/
│   ├── python/            # paquete `agrotwin` (PyO3 + maturin): GemeloDigital, Layer, layerfn, train
│   ├── js/                # napi-rs (Node)
│   └── wasm/              # wasm-bindgen (navegador: explain, plan, validación)
├── cli/                   # agrotwin search · run · publish · review · mcp (local)
├── server/                # opcional: gRPC/HTTP + Arrow Flight
├── web/                   # editor de nodos (lee/escribe .twin.yaml)
└── tests/conformance/     # suite común a todos los bindings
```

---

## 10. Decisiones y precio

| Decisión | Por qué | Precio |
|---|---|---|
| Plano de control en Rust desde el día 1 | la semántica se escribe una sola vez; WASM gratis | iterar en la semántica es más lento que en Python |
| Kernels pesados empiezan como plugins Python | aprovechar xarray/rasterio/GDAL sin reescribir | GIL y despliegue con Python al principio |
| GDAL/PROJ/GEOS no se reescriben | décadas de optimización | dependencia nativa en cada binding |
| IR versionado por operación | gemelos guardados siguen funcionando | disciplina: nunca cambiar `@1` |
| `train()` vive en el SDK de Python | el ecosistema de ML está ahí | entrenar solo desde Python; el resultado (ONNX + tarjeta) sí es portable |

Fases de implementación: [ROADMAP.md](ROADMAP.md). Ejemplos de uso: [EXAMPLES.md](EXAMPLES.md).
