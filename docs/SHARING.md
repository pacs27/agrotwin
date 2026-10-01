# Compartir flujos y modelos

> **Open source, sin servidor propio, todo se ejecuta en tu ordenador con tus claves.**
> HuggingFace Hub es el registro; una CLI busca, descarga y ejecuta; una web estática hace de catálogo.

Objetivo: que cualquiera pueda **subir** un flujo o un modelo de forma fácil, que otros lo **comenten y valoren**, y que tú puedas **buscar** un modelo GIS o un flujo y **ejecutarlo en local**.

---

## 1. Piezas

| Necesidad | Dónde vive | Coste |
|---|---|---|
| Ficheros de modelos y flujos | repos de HuggingFace con la etiqueta `agrotwin` | 0 |
| Cuentas, login y permisos | HuggingFace | 0 |
| Likes, comentarios y reseñas | Discussions de HuggingFace | 0 |
| Moderación | HuggingFace + `blocklist.yaml` en el repo de agrotwin | 0 |
| Índice de búsqueda | `index.json` / `index.parquet` generado por una GitHub Action | 0 |
| Web del catálogo y editor de nodos | estática en GitHub Pages (motor en WASM) | 0 |
| Subir sin terminal | HF Space con "Iniciar sesión con Hugging Face" | 0 |
| Validación de lo publicado | la misma GitHub Action, con los datos de `example/` | 0 |
| **Ejecución** | **el ordenador del usuario, con sus claves** | el usuario |

```
  autor ── agrotwin publish / Space de subida ──► HuggingFace (repos, likes, discussions)
                                                        │
                                       GitHub Action nocturna: recorre, valida, puntúa
                                                        ▼
                                  index.json / index.parquet + web estática (GitHub Pages)
                                                        │
  usuario ◄── agrotwin search / run (local, con sus claves) ◄┘
```

---

## 2. Modelos

### 2.1 Qué es un modelo publicado

```
paco/olivos-satelite/
├── model.onnx              # ONNX o safetensors (sin pickle)
├── twin-model.yaml         # tarjeta compatible con STAC MLM (§7.1 del README)
├── model.stac.json         # generado
├── README.md               # front-matter: library_name: agrotwin, tags, licencia (SPDX)
└── example/                # tile pequeño para probarlo
```

Etiquetas que pone `publish`: `agrotwin`, `agrotwin-model`, la tarea (`object-detection`…), el cultivo en EPPO (`OLVEU`), la región (`ES`) y la resolución (`res-0.4m`).

### 2.2 Cuatro formas de subirlo

**Requisito único:** cuenta gratuita en huggingface.co. Para la terminal, además, `hf auth login` una vez con un token de escritura.

1. **Terminal**
   ```bash
   yolo export model=best.pt format=onnx

   agrotwin publish best.onnx --name olivos-satelite
   #  Detectado: entrada 1×3×640×640, salida de detección
   #  ? Tarea: detection
   #  ? Cultivo: olivo → OLVEU
   #  ? Resolución de entrenamiento: 0.4 m
   #  ? Bandas: red, green, blue
   #  ? Licencia: Apache-2.0
   #  ✓ tarjeta válida · ✓ prueba en example/
   #  ✓ https://huggingface.co/paco/olivos-satelite
   ```
   La tarjeta, el README y las etiquetas se generan solos. Solo pregunta lo que no puede deducir del ONNX.

2. **Python, al terminar de entrenar**
   ```python
   m.push("hf://paco/om-olivar")      # la tarjeta sale de las layers usadas en train()
   ```

3. **Web, sin terminal: Space de subida.** Inicias sesión con tu cuenta de HF, arrastras el `.onnx`, rellenas un formulario (cultivo, resolución, bandas, licencia, imagen de ejemplo) y el Space valida y crea el repo **en tu cuenta**.

4. **Tu IA.** "Publica este modelo" → la herramienta `publish` de `agrotwin mcp` hace lo mismo que la terminal.

También se puede subir a mano en la web normal de HF. En ese caso el validador nocturno avisa si la tarjeta está incompleta.

---

## 3. Flujos

### 3.1 Qué es un flujo

Un `.twin.yaml` **con parámetros y firma**, como una función. Entradas y salidas son variables del catálogo, así que los flujos encajan entre sí.

```yaml
flow: contar-olivos-satelite
version: 1.2.0
description: Cuenta olivos y detecta marras desde imagen de satélite de 0,3–0,5 m.
license: Apache-2.0

inputs:
  area:  { type: polygon }
  image: { variable: rgb, res: [0.3 m, 0.5 m] }

outputs:
  arboles: { variable: plants, domain: Points }
  marras:  { variable: missing_plants, domain: Points }

requires:
  keys: []                      # p. ej. [CDSE_KEY] si usa Sentinel; nunca las claves en sí
  code: false                   # true si trae plugins Python

uses:
  - hf://olivelab/olive-trees-sat@3f9a2c1      # versión fijada

layers:
  arboles: "model('hf://olivelab/olive-trees-sat@3f9a2c1')(image)"
  marras:  "gaps(arboles, spacing='auto')"
```

### 3.2 Qué es un flujo publicado

```
olivelab/contar-olivos-satelite/
├── flow.twin.yaml
├── agrotwin.lock         # versiones exactas (hash) de modelos y subflujos
├── README.md             # descripción + etiquetas (agrotwin, agrotwin-flow, cultivo, tarea…)
├── preview.png           # mapa de resultado (generado al publicar)
├── example/              # datos pequeños para probarlo SIN claves
│   ├── area.geojson
│   └── orto_sample.tif
└── plugins/              # opcional: código Python (el catálogo lo marca "contiene código")
```

`example/` es obligatorio: permite ejecutar `agrotwin run <flujo> --example` sin claves ni datos propios, y es lo que usa el validador.

### 3.3 Tres formas de crearlo

1. **Desde un script que ya funciona** (lo más habitual):
   ```python
   gd.export_flow("contar-olivos-satelite",
                  inputs={"area": gd.area, "image": gd.sat.rgb},   # lo concreto pasa a parámetro
                  outputs=["arboles", "marras"],
                  example=True)                                    # recorta una muestra pequeña
   ```
2. **En el editor de nodos** (web estática, el motor corre en el navegador): dibujas, valida en vivo, descargas o publicas con login de HF.
3. **Con tu IA**: "convierte esto en un flujo y publícalo". La IA escribe el YAML, el motor lo valida y tú confirmas.

### 3.4 Publicar, usar, modificar

```bash
agrotwin publish ./contar-olivos-satelite
#  ✓ flujo válido (tipos y unidades)
#  ✓ fijadas versiones: olive-trees-sat@3f9a2c1
#  ✓ ejecutado con example/ → 214 árboles · preview.png generado
#  ✓ https://huggingface.co/olivelab/contar-olivos-satelite

agrotwin run olivelab/contar-olivos-satelite --area finca.geojson --image orto.tif -o arboles.geojson
agrotwin fork olivelab/contar-olivos-satelite      # copia local; al publicar guarda forked_from
agrotwin update ./mi-flujo                         # actualiza el lock a versiones nuevas
```

Desde Python:

```python
from agrotwin import flow
arboles = flow("hf://olivelab/contar-olivos-satelite")(area="finca.geojson", image="orto.tif")
```

### 3.5 Componer flujos

```yaml
flow: olivar-mensual
uses:
  - hf://olivelab/contar-olivos-satelite@3f9a2c1
  - hf://agrolab/vigor-por-arbol@a81d0e4
layers:
  arboles: "flow('contar-olivos-satelite')(area, image)"
  vigor:   "flow('vigor-por-arbol')(arboles, ndvi=sentinel2.ndvi)"
```

El motor comprueba que la salida de uno encaja con la entrada del otro (variable, dominio, unidades). El lock fija todo el árbol: si alguien actualiza una pieza, tu flujo no cambia hasta `agrotwin update`.

### 3.6 Compartir sin publicar

Un flujo es texto: se puede pasar como fichero o URL.

```bash
agrotwin run ./flow.twin.yaml ...
agrotwin run https://gist.github.com/.../flow.twin.yaml ...
```

Solo lo publicado en HF tiene likes, comentarios y sale en el catálogo.

---

## 4. Buscar y ejecutar

```bash
agrotwin search "contar olivos" --crop olive --res 0.4m
#  ★ 128  4.6  olivelab/contar-olivos-satelite   flujo · detección · 0,3–0,5 m · Apache-2.0
#  ★  41  4.2  paco/olive-tree-detector          modelo · dron 0,01–0,10 m ⚠ no encaja con 0,4 m
#  ★   9  —    uco/olivos-superintensivo         modelo · 0,3 m · AGPL-3.0

agrotwin search --kind flow --output plants --where finca.geojson
agrotwin search --mine                           # tus repos, también privados (con token)

agrotwin info olivelab/contar-olivos-satelite    # entradas, claves que pide, código, reseñas
agrotwin run olivelab/contar-olivos-satelite --example
```

`search` descarga el índice (`index.parquet`) y filtra en local por texto, tipo, tarea, cultivo, resolución, zona de validez, variables de entrada/salida, licencia y nota. Lo recién publicado que aún no está en el índice se encuentra consultando HF directamente (`--live`).

---

## 5. Comentar y valorar

```bash
agrotwin like     olivelab/contar-olivos-satelite
agrotwin review   olivelab/contar-olivos-satelite --stars 4 --text "bien en tradicional, falla en setos"
agrotwin comments olivelab/contar-olivos-satelite
```

HF solo tiene likes, así que las reseñas son **comentarios en Discussions con una plantilla** que el índice sabe leer:

```text
⭐ 4/5 · olivar tradicional · Jaén · imagen 0,4 m · funcionó
bien en tradicional, falla en setos
```

`review` rellena automáticamente el contexto (cultivo, región aproximada y resolución) a partir de tu última ejecución de ese flujo o modelo, si la hay. Nunca incluye la geometría de tu finca.

---

## 6. Catálogo (sin servidor)

Una **GitHub Action** en el repo de agrotwin, cada noche (o cada hora):

1. Lista los repos de HF con la etiqueta `agrotwin`.
2. Valida la tarjeta o el flujo contra el schema y lo ejecuta con `example/`.
3. Recoge likes, descargas y reseñas, y calcula la nota media.
4. Aplica `blocklist.yaml`.
5. Publica `index.json` e `index.parquet` en GitHub Pages.

La **web del catálogo** es estática y lee ese índice (con DuckDB-WASM si crece). Cada ficha muestra:

- descripción, vista previa y, en los flujos, el diagrama de nodos,
- entradas, salidas y **claves que pide**,
- si contiene código,
- zona de validez en un mapa,
- modelos y flujos que usa, y de cuál es fork,
- nota, likes, descargas y enlace a los comentarios en HF,
- el comando para ejecutarlo: `agrotwin run …`.

---

## 7. Claves

- Un flujo **declara** qué claves necesita (`requires.keys`), nunca las contiene.
- `agrotwin run` las busca en variables de entorno, `.env` o el llavero del sistema. Si falta alguna, dice cuál es y dónde conseguirla.
- El token de HF solo hace falta para publicar, dar like o comentar. Buscar y ejecutar no lo necesitan.

---

## 8. Seguridad al ejecutar cosas de otros

| Qué | Riesgo | Política |
|---|---|---|
| Flujo (`.twin.yaml`) | ninguno: lo parsea el motor, sin `eval` | se ejecuta directamente |
| Modelo ONNX / safetensors | ninguno | se ejecuta directamente |
| Pickle, `.pt` | ejecuta código al cargar | rechazado salvo `--allow-pickle` |
| `plugins/` Python | ejecuta código | rechazado salvo `--trust-code`, que antes muestra el código |
| Versiones | el autor puede cambiar el repo | se fija el hash del commit; el resultado guarda qué se usó |

---

## 9. Con IA, en local

`agrotwin mcp` arranca un servidor MCP **en tu máquina** con tus claves. Tu asistente puede usar `search`, `info`, `plan`, `run`, `publish` y `review` sin que nada salga de tu ordenador, salvo las descargas de datos y modelos. La IA busca primero flujos existentes y bien valorados antes de componer uno nuevo, y enseña el `plan` antes de ejecutar.

---

## 10. Límites

- **No es instantáneo.** Lo publicado entra en el catálogo en la siguiente ejecución de la Action. Con `--live` se ve al momento.
- **Los Spaces gratuitos se duermen** tras días sin uso. La primera visita tarda en despertarlos.
- **Dependencia de HF.** El formato es abierto (YAML + ONNX + STAC MLM), así que la CLI puede apuntar a GitHub, Zenodo o S3 cambiando solo el origen de descarga.
- **Solo haría falta un servidor** si se quisiera ejecutar flujos para otros, que queda fuera del objetivo.

---

## 11. Referencia de la CLI

| Comando | Qué hace | Necesita token HF |
|---|---|---|
| `agrotwin search` | busca flujos y modelos | no |
| `agrotwin info` | ficha completa | no |
| `agrotwin run` | ejecuta en local (`--example` para probar) | no |
| `agrotwin fork` | copia local de un flujo | no |
| `agrotwin update` | actualiza el lock | no |
| `agrotwin publish` | valida, genera tarjeta y vista previa, sube | sí |
| `agrotwin like` | me gusta | sí |
| `agrotwin review` | reseña con estrellas | sí |
| `agrotwin comments` | lee los comentarios | no |
| `agrotwin mcp` | servidor MCP local para tu IA | no |
