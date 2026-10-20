# Quick start

In ten minutes: install agrotwin, open an example, build your first twin on the map, and see the
same twin as a file you can check, run and share.

A **twin** is a set of **steps** (boxes) wired together. Each step does one thing: fetch
satellite images, compute an index, summarise it over a field. You say what you want to know;
the engine fetches the data, clips it to your field, puts it on one grid and computes the rest.

Prefer pictures? The [tutorial](TUTORIAL.md) walks through the editor with screenshots.

## 1. Install

agrotwin runs in Docker, so you need nothing else. Install
[Docker Desktop](https://www.docker.com/products/docker-desktop/) (or Docker Engine on Linux),
start it, then:

```sh
# macOS and Linux
git clone https://github.com/pacs27/agrotwin.git && cd agrotwin && ./install.sh
```

```bat
:: Windows (Command Prompt)
git clone https://github.com/pacs27/agrotwin.git && cd agrotwin && install.cmd
```

The first build compiles the engine and takes a while. When it ends, type:

```sh
agrotwin
```

The editor opens in your browser at http://127.0.0.1:8765, on your folder `~/agrotwin`. That
folder holds everything of yours: your twins, flows and functions. Results are cached in
`~/.cache/agrotwin`, so a second run of the same thing is instant. `Ctrl-C` in the terminal
stops the editor.

To install from source instead (no Docker), see [Install](../README.md#install) in the README.

## 2. Open an example

The editor has four parts:

```
┌───────────────────────────────── top bar: twin, Save, Run ─────────────────────┐
│ palette  │  graph: your steps as boxes, each showing its result      │ inspector │
│ (steps   ├───────────────────────────────────────────────────────────┤ (the      │
│ to add)  │  Map · Chart · Console · Docs                             │ selected  │
│          │                                                           │ step)     │
└──────────┴───────────────────────────────────────────────────────────┴───────────┘
```

1. Click the twin's name in the top bar and pick an example under **Examples**, for instance
   `ndvi_mean_per_image`. Every example runs on a real parcel from a public register.
2. Press **Run** (▶). Each box computes in turn and shows its result inside it: a thumbnail, a
   number or a small curve.
3. Click a box. Its result appears on the **Map**; the slider under the map moves through its
   dates. The **Chart** tab draws it over time. The inspector on the right shows its settings.
4. The ⓘ beside a step's name opens its page in the **Docs** tab: what it does, its inputs and
   settings, and examples that use it.

An example is never changed on disk. Edit it freely; **Save** keeps your copy in `~/agrotwin`.

## 3. Build your first twin

Press **New** in the top bar for an empty twin. The canvas suggests three steps; here they are.

**Draw your field.** Click the map's corners of your field, then press `Enter` (or double
click). A **Polygons** step (`core/shape@1`) appears in the graph: your field.

**Add data about it.** In the palette, under **Sources**, add **Sentinel-2**. It comes already
connected to your field. Select it and set, in the inspector:

- `start` and `end`: the season, for example `2026-05-15` and `2026-07-15`;
- `cloud_max`: the most cloud a scene may have, for example `20` (%).

Sentinel-2 gives every band as its own output (`nir`, `red`, `green`...), clipped to your field,
with clouds and their shadows already removed.

**Compute.** Add **Spectral index** from **Raster**, and wire the Sentinel-2 `nir` and `red`
outputs into it (drag from an output port to the box). Set `index` to `ndvi`. Then add
**Zonal statistics**, wire the NDVI and your field into it, and set `stat` to `mean`.

Press **Run**. The zonal statistics box now holds one NDVI per image, the field's mean, rising
from about 0.2 in May to 0.77 in July as the maize grows. Click the NDVI box to see the field
image by image on the map, or open **Chart** to see the curve with the field's spread shaded.

While you build, the engine checks every step: units, grids, dates and settings. A wrong one is
marked at once with what to write instead, before anything is downloaded.

**Save** writes the twin to `~/agrotwin` as a `.twin.yaml` file.

## 4. The same twin as a file

What the editor saves is plain text, the **Twin IR**. The twin you just built reads:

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

Each node has an `id`, an `op` (a namespace, a name and a version: `core/zonal_stats@1`), the
`inputs` it reads (other ids; `bands.nir` is one output of `bands`) and its `params`. The editor
and the file are two views of the same twin: change the file and the editor reloads it.

Ask the engine what each step gives, without downloading anything:

```sh
agrotwin check field.twin.yaml
```

```
  plot             core/shape@1                 shape in 1
  bands            sentinel2/l2a@2              outputs in 1
  ndvi             core/spectral_index@1        ndvi pointwise in 1 10m EPSG:32630
  mean_ndvi        core/zonal_stats@1           ndvi reduce in 1 10m EPSG:32630
ok: 4 nodes
```

The engine worked out the variable (`ndvi`), its units (`1`, unitless), the grid (10 m) and the
working CRS (the field's UTM zone, `EPSG:32630`). Make a mistake, say `index: ndvii`, and
`check` says what is wrong and what to write instead.

To find steps and their settings from the terminal:

```sh
agrotwin ops                       # every op, by source and sector
agrotwin ops core/zonal_stats@1    # one op in full: inputs, settings, outputs
```

Spellings are flexible on the way in and exact on the way out: `2026-05-15` becomes
`2026-05-15T00:00:00Z`, `daily` or `24h` becomes `P1D`, `epsg:32630` becomes `EPSG:32630`. The
saved file always uses the exact form, so the same twin is the same file whoever wrote it.

## 5. From Python

With agrotwin installed from source, the Python binding loads and runs the same file:

```python
from agrotwin import Twin

tw = Twin.load("field.twin.yaml")
out = tw.run(tw["mean_ndvi"])
rows, cols, values, times = out["mean_ndvi"]
for t, v in zip(times, values):
    print(t[:10], round(v, 2))
```

```
2026-05-21 0.17
2026-05-24 0.16
...
2026-06-30 0.73
2026-07-03 0.77
```

`tw.last_run` says what was computed and what came from the cache. A second run computes
nothing.

## 6. Serve it, or share it

**Serve it.** `agrotwin run field.twin.yaml` runs the twin as a service: it answers the URLs in
its `endpoints:` (any plot a request brings, by `?bbox=` or a posted GeoJSON, and any setting
the endpoint lists in `params:`, by `?<setting>=<value>`), takes readings
from webhooks and MQTT, and ticks its `triggers:` on a schedule to send alerts by email, MQTT,
HTTP or Telegram. See [`examples/ndvi_http.twin.yaml`](../examples/ndvi_http.twin.yaml).

**Run it over many fields.** A twin is the recipe; a **run** is that recipe over one field, with
values of its own. Pick **Runs** beside the twin's name, type a name (`north_block`) and draw its
plot or change its settings: with a run on show, its settings and shapes are its own and the twin
keeps the steps for every run. Each run keeps its readings, its triggers and its own live
service (`agrotwin run ~/agrotwin/runs/north_block`). From a terminal:
`agrotwin runs new north_block --twin olives.twin.yaml plot=@north.geojson sowing=2026-03-01`.

**Share it.** The editor's home (the house icon) is **agrotwin cloud**, a free hub of the
community's twins and flows. Sign in with Google to publish yours (private first, public with
one click), sync them across computers, and rate and comment on others'. A shared twin is only
text: opening one runs no program and reaches none of your keys or data.

**Turn a chain into one box.** Select several steps and group them (`Ctrl/⌘ G`), or save a twin
with a `flow:` block to make a **flow**: one reusable step with its own settings, which other
twins drop in and can always open back into its steps.

## Next

- [Examples](../examples/README.md): 78 twins on real parcels, from tree counting to irrigation
  networks. The quickest way to learn a step is to open an example that uses it.
- [Ops](ops/README.md): one page per step, the same pages the editor's **Docs** tab shows.
- [Plugins](../plugins/README.md): AquaCrop, EPANET, drone photogrammetry, Earth Engine,
  WhiteboxTools, and how to write your own.
- [Design](DESIGN.md): variables, layers, domains and how the engine aligns them.
