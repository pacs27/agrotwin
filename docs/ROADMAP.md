# Fases

Cada fase termina con **un caso real funcionando de punta a punta**, no con piezas sueltas.

El cambio respecto a la idea inicial ("Python primero, Rust al final") es que el **plano de control** (IR, catálogo, unidades, inferencia, planificador) es Rust desde la fase 1, porque es lo que comparten todos los lenguajes. Lo que empieza en Python son los **kernels pesados**, como plugins, y migran más tarde sin que el usuario lo note. Ver [ARCHITECTURE.md](ARCHITECTURE.md).

```
0 Vocabulario + IR ─► 1 Motor mínimo + Python ─► 2 Modelos ─► 3 Gemelo vivo ─► 3b Redes de riego
                                                                     │
                                                                     ▼
                                   4 Compartir ─► 5 Multilenguaje y agentes ─► 6 Rendimiento
```

---

## Fase 0 · Vocabulario y contrato

**Objetivo:** que todo hable el mismo idioma antes de escribir motor.

- `catalog/variables.yaml` como **índice sobre CF / STAC / ISOBUS DDI / EPPO / UCUM**, con `cell_methods`, partiendo de los alias de Finquet. Id estándar si existe (CF primero); si no, `agrotwin:<alias>`. Mapeos verificados uno a uno.
- `variables.schema.json` y `@context` JSON-LD **generado** desde el catálogo.
- **Twin IR v0** en `ir/` (protobuf + JSON Schema): nodos, operaciones con versión, `LayerSpec`, errores con `fix`.
- Esqueleto de `tests/conformance/`: los primeros grafos IR con su salida esperada.

**Hecho cuando:** el caso 11.1 se puede escribir a mano como IR y validar con el schema.

---

## Fase 1 · Motor mínimo + SDK de Python

**Objetivo:** validar el modelo de layers con el motor real, no con un prototipo que luego se tira.

- `engine/` (Rust): carga del catálogo, unidades UCUM, `graph.add` con inferencia de spec, `explain`, `plan` sencillo, ejecutor local con tiles.
- `plugins/core` (Rust): aritmética, `expr` (parser de fórmulas), `where`, `clip`, `by`, alineación (resample, broadcast punto → rejilla, interpolación temporal).
- `plugins/python`: conectores `sentinel2`, `aemet`, `file` y la lectura raster con rasterio/xarray, como plugins in-process.
- `bindings/python` (PyO3 + maturin): `GemeloDigital`, `Layer` lazy con operadores, `@layerfn`.
- Salidas `geojson` y `cog`.

**Hecho cuando:** el **caso 11.1** (balance de agua) funciona desde Python y su IR pasa la suite de conformidad.

**Riesgo:** iterar en la semántica es más lento en Rust. Mitigación: el núcleo es pequeño y las operaciones nuevas pueden empezar como `@layerfn` en Python y pasar a Rust cuando se estabilicen.

---

## Fase 2 · Modelos

**Objetivo:** IA plug-and-play.

- Tarjeta `twin-model.yaml` **compatible con STAC MLM**: carga y validación en el motor, export a `model.stac.json`.
- Plugin `onnx` nativo (Rust, `ort`): portable a todos los lenguajes.
- Adaptadores por tarea: `pixel`, `detection`, `points`.
- PyTorch y modelos sin ONNX: plugin in-process de Python.
- `train()` con CV espacial y `push()` a HuggingFace (en el SDK de Python; exporta ONNX + tarjeta).

**Hecho cuando:** los **casos 11.2** (contar plantas) y **11.4** (MO desde satélite) funcionan.

---

## Fase 3 · Gemelo vivo

**Objetivo:** pasar de script a sistema.

- `.twin.yaml` ⇄ IR (es la misma cosa serializada).
- Caché por contenido (Zarr / COG / GeoParquet) y recálculo incremental por bloque temporal.
- Escenarios que comparten caché.
- Disparadores (`on`, `every`, `on_new`) y salidas de campo `modbus` e `isoxml` en Rust.

**Hecho cuando:** el **caso 11.3** (prescripción de N) se recalcula solo al llegar una escena nueva.

---

## Fase 3b · Redes de riego

**Objetivo:** unir agronomía e hidráulica.

- Dominio `Network` en el motor y `.on()` (transfer) entre dominios.
- Programación de riego por sector.

**Hecho cuando:** el **caso 11.5** (NDVI → EPANET → riego real) cierra el balance.

---

## Fase 4 · Compartir flujos y modelos

**Objetivo:** que cualquiera suba, valore y reutilice flujos y modelos, **sin servidor propio** y ejecutando siempre en local con sus claves. Ver [SHARING.md](SHARING.md).

- Formato de flujo: `.twin.yaml` con `inputs`/`outputs` tipados, `requires` (claves, código), `uses` fijado y `agrotwin.lock`; `gd.export_flow()` y `flow("hf://…")`.
- CLI: `search`, `info`, `run` (`--example`), `fork`, `update`, `publish`, `like`, `review`, `comments`.
- HuggingFace como registro: etiquetas `agrotwin`, `agrotwin-model`, `agrotwin-flow`; reseñas con plantilla en Discussions.
- GitHub Action que valida lo publicado con `example/`, aplica `blocklist.yaml` y genera `index.json`/`index.parquet`.
- Web estática del catálogo en GitHub Pages y Space de subida con login de HF.
- `agrotwin mcp`: servidor MCP local para usarlo desde cualquier IA.

**Hecho cuando:** alguien externo publica un YOLO de olivos con `agrotwin publish`, aparece en el catálogo, y otra persona lo encuentra con `agrotwin search`, lo ejecuta en local y deja una reseña.

---

## Fase 5 · Multilenguaje y agentes

**Objetivo:** que el mismo gemelo se use desde cualquier sitio.

- `bindings/js` (napi-rs) y `bindings/wasm` (validación, `explain` y `plan` en el navegador).
- `server/`: IR por HTTP/gRPC y resultados por Arrow Flight.
- Plugins como componentes WASM (WIT) para reglas de terceros.
- Editor de nodos web (estático, motor en WASM) que lee, escribe y publica `.twin.yaml`.

**Hecho cuando:** la suite de conformidad pasa en Python, JS y WASM, y un agente resuelve por `agrotwin mcp` el caso 11.1 sin código.

---

## Fase 6 · Rendimiento

**Objetivo:** escalar, **solo después de medir** casos reales.

- Pasar a Rust los kernels Python que más pesen en los perfiles.
- Fusión de fórmulas: subgrafo pointwise → un único kernel.
- Operadores temporales por píxel (balance acumulado sobre millones de píxeles).
- Índices espaciales (`rstar`) para sensores, árboles y monitor de cosecha.
- Ejecutores distribuidos (workers remotos, Dask/Ray) y GPU.

**Hecho cuando:** 100 fincas del caso 11.1 se recalculan en batch con caché compartida en un tiempo objetivo fijado en la fase 1.

---

## Resumen

| Fase | Entregable clave | Caso |
|---|---|---|
| 0 | catálogo de variables + Twin IR v0 | 11.1 escrito como IR |
| 1 | motor Rust + SDK Python | 11.1 |
| 2 | tarjeta STAC MLM + ONNX + `train()` | 11.2, 11.4 |
| 3 | caché, incremental, disparadores, Modbus/ISOXML | 11.3 |
| 3b | `Network` + EPANET | 11.5 |
| 4 | flujos compartibles, CLI, catálogo estático, `agrotwin mcp` | YOLO de olivos publicado, buscado y ejecutado por otro |
| 5 | JS, WASM, servidor opcional, editor | 11.1 desde JS y por agente |
| 6 | kernels en Rust, fusión, distribuido, GPU | 11.1 × 100 fincas |
