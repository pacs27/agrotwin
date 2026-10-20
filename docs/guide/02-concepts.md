# Key concepts

Eight ideas explain almost everything in agrotwin. Each one has a picture and a small example.
Read this page once; every other page uses these words.

**The idea in one line:** you say *what* you want to know, *where* and *when*. agrotwin works
out the rest.

## 1. Everything is a variable, at a place and a time

You do not ask agrotwin to "download Sentinel-2 scene S2A_30TYM". You ask for a **variable**
(NDVI, rain, elevation) **over a place** (your field) **and a time** (this spring). The engine
finds the data, puts it on the same grid as everything else, and computes the rest.

![You ask for NDVI, over your field, in spring; agrotwin finds, aligns and computes it, and gives back a map](../images/tutorial-concept-ask.svg)

**Example.** "NDVI of my maize field, April to June" is a complete request. You never say which
satellite, which tile or which file.

## 2. Twin and step

A **twin** is a set of **steps** wired together. Each step is one box with one job, and it reads
the boxes before it. The whole thing is saved as one text file, `field.twin.yaml`.

![Five steps in a row: plot, ndvi_bands, ndvi, mean_ndvi and dense, wired left to right](../images/tutorial-concept-twin.svg)

Think of it as a **recipe**: first the field, then the images, then the index, then a number.
A twin holds no data. Running it fetches, computes and caches the data.

The editor and the file are two views of the same twin. Edit one and the other follows.

### What a step looks like in the file

In the file a step is a **node**: a name you choose, what it does, what it reads, its settings.

![A step in the file, with its four lines labelled: id, op, inputs and params](../images/tutorial-concept-step.svg)

```yaml
- id: ndvi                         # your name for this box
  op: core/spectral_index@1        # what it does: namespace / name @ version
  inputs: [ndvi_bands.nir, ndvi_bands.red]
  params: { index: ndvi }          # its settings
```

An **op** is the *kind* of step, like `core/zonal_stats@1` or `sentinel2/l2a@2`. Before the slash
is who provides it; after `@` is the version.

Two rules keep the palette small and easy to learn:

- **One step, one job.** A source fetches. An index computes. A statistic summarises. Nothing does
  all three. Bigger things are chains of steps.
- **Any step works for any crop, sensor or place.** There is no "count olive trees" step. There
  are steps for peaks, smoothing and sums, and counting trees is one way to wire them.

[All the steps](04-nodes.md) are listed by sector.

## 3. Layer

A **layer** is what flows from one step to the next: a **variable** (what it measures, in which
units) over a **domain** (where it has values), maybe at several **times**.

![The four kinds of layer: grid, points, shapes and per-zone numbers, and a grid repeated over five dates](../images/tutorial-concept-layers.svg)

- **Grid:** a map of pixels. Satellite images, elevation.
- **Points:** a probe, a weather station, soil samples.
- **Shapes:** polygons. Your fields and zones.
- **Per zone:** one number for each shape, like the mean NDVI of each field. It has no pixels.
  *Rasterize zone values* puts it back on the map.

**Example.** Click any box in the editor and its layer shows on the map. The box itself shows a
thumbnail for a map, a big number for a statistic, or a small curve for a series.

## 4. Units and variables

Every layer knows its **units**, written in UCUM (`mm`, `Cel`, `kg/ha`, `1` for none). The engine
checks them as you build, before anything is downloaded.

![Left, adding 12 mm and 21 degrees C is an error with a fix. Right, 5 mm per day times 30 days gives 150 mm](../images/tutorial-concept-units.svg)

- Adding rain (mm) to temperature (°C) is an error at once, and the error says how to fix it.
- Multiplying two layers multiplies their units. *Convert units* turns `kg/ha` into `t/ha`.
- Variables (`ndvi`, `rain`, `et0`...) come from a shared **catalog**. It also says how a variable
  behaves when the scale changes: rain is **summed** over a week, temperature is **averaged**.

## 5. Alignment: one grid, one clock

Sentinel-2 comes at 10 m every few days. Rain comes from a station each day. A probe reports every
15 minutes. You do not resample anything by hand.

![Sentinel-2, a weather station and a soil probe go in; the engine applies each variable's rule; one grid and one clock come out](../images/tutorial-concept-align.svg)

The engine brings layers to a common grid when a step needs them together, using the rule of each
variable. It works in the field's own UTM zone (the **working CRS**) so distances and areas are in
metres. The reprojections it adds are shown in the graph.

Time is UTC. A time can be **relative**: `now-P30D` is thirty days ago, so a live twin always looks
at the last month.

## 6. Settings and scenarios

A setting can be typed in the step, or come from a **setting step**: *Number*, *Datetime* or
*Choice* holds one value you reuse in many places. A step's setting then says
`{ from: sowing_date }` and follows it. The editor draws that connection as a dashed wire.

A **scenario** is the same twin with some layers replaced by a number or by another layer: "dry
year", "more nitrogen". Click an empty part of the canvas to open the twin's page, type a name
under **Scenarios** and press Add. Show it (the eye icon), select a layer and give it a value.
Only the steps that read a replaced layer are computed again.

## 7. The cache

The first run of a step computes. A second run of the same step with the same inputs reads its
result from `~/.cache/agrotwin`.

![First run: all five steps computed. After changing one setting in the third step, the first two come from cache and the last three are computed again](../images/tutorial-concept-cache.svg)

Change one setting and only the steps after it run again. The cache button in the top bar shows
how much space the kept results take and lets you clear them. A cleared result is simply computed
again when needed.

## 8. Flow and run

A **flow** is a chain of steps packed into one reusable box with its own few settings. Select
steps and group them (`Ctrl/⌘ G`), or save a twin with a `flow:` block. You can always open it
back into its steps. Flows are plain text, so they are safe to share.

![Three steps inside a dashed frame are grouped into a single box, ndvi_over_plot](../images/tutorial-concept-flow.svg)

A **run** is a twin over one particular field, with values of its own: its plot, its sowing date,
its readings. One twin, many fields.

![One twin feeds three runs: maize in the north, olives by the river, vines on the hill, each with its own results](../images/tutorial-concept-runs.svg)

See [Live twins, runs and sharing](05-live-and-sharing.md).

## Good to know

### One language

The engine reads many spellings and writes exactly one, so a twin is the same file whoever wrote
it. You can type any of these; the first column is what you wrote, the second is what is saved.

- Frequency: `12min`, `720s`, `PT12M` → `PT12M`. And `daily`, `24h` → `P1D`.
- Time: `2025-04-01` or `2025-04-01T10:00+02:00` → `2025-04-01T00:00:00Z` (UTC).
- Coordinate system: `epsg:32630` or `32630` → `EPSG:32630`.
- Words: trimmed and lowercased.

It never guesses. `1m` could be a minute or a month, so it is an error, and the error says what
to write.

### Errors say how to fix themselves

Every step is checked as you add it: units, grids, dates and settings. A wrong one is marked at
once with the problem and a **fix**, for example the list of words a setting accepts. Nothing is
downloaded until the twin is right, so a mistake costs seconds, not a long download.

### Plugin

A **plugin** adds steps to the palette: crop models, hydraulics, drone processing, extra
satellites, or your own function. See [Plugins](06-plugins.md).

---

Next: **[Build your own twin](03-build-a-twin.md)**.
