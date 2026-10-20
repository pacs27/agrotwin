# Build your own twin

You know the editor and the words. Now build things. Each recipe below is a small twin: what it
answers, the steps in order, and the same twin as a file. Build one in the editor, or paste the
file in (`New`, then the console, or save it as `~/agrotwin/<name>.twin.yaml`).

Before you start, three habits that make everything easier:

- **Build from the left.** Add a source, look at its result, add the next step, look again. A step
  is cheap to check, because each box shows its result.
- **Read the red.** A box that cannot work is marked at once and says what to write instead.
  Nothing is downloaded until the twin is right.
- **Save often.** *Save* keeps your twin in `~/agrotwin`. An example is never changed on disk; open
  one, change it, and *Save* keeps your own copy.

## How to add, wire and set a step

1. **Add.** Drag a step from the palette onto the graph, or select a box and use **Add a next step**
   (it lists the steps that can read that box's result). The palette search finds a step by what
   you want to do.
2. **Wire.** Drag from the output port on a box's right edge to the input port of the box that
   should read it. A source with many outputs (Sentinel-2 has one per band) has one port each:
   `bands.nir`, `bands.red`.
3. **Set.** Click the box. Its settings are on the right. Words are dropdowns with the choices the
   engine knows; numbers and dates accept many spellings and show you the one they were read as.
4. **Look.** Press **Run** (the whole twin) or **Compute again** on one box. Click the box to see
   its result on the map or under **Chart**.

## Your field

Almost every twin starts with a field.

- **Draw it.** Press **New**, click the corners on the map, press `Enter` (or double click). A
  **Polygons** step (`core/shape@1`) appears.
- **Load it.** On a Polygons step choose **Load a file** and pick a GeoJSON.
- **Spain only: read it from the register.** The SIGPAC plugin gives an enclosure by its
  reference, or every enclosure over an area, as a shape.

Everything that follows takes this shape as its input.

## Recipe 1: How green is my crop, and how did it grow?

*Answers: the field's mean NDVI for each satellite image of a season.*

1. **Polygons**: your field.
2. **Sentinel-2** with the field wired in. Set `start`, `end` and `cloud_max` (the most cloud a scene
   may have, in %).
3. **Spectral index**, with the `nir` and `red` outputs wired in. Set `index` to `ndvi`.
4. **Zonal statistics**, with the NDVI and the field wired in. Set `stat` to `mean`.

```yaml
ir: agrotwin/1
nodes:
  - id: plot
    op: core/shape@1
    params: { geometry: { type: Polygon, coordinates: [[[-0.2397, 41.8217], [-0.2365, 41.8243], [-0.2378, 41.8268], [-0.2404, 41.8267], [-0.2431, 41.8243], [-0.2397, 41.8217]]] } }
  - id: bands
    op: sentinel2/l2a@2
    inputs: [plot]
    params: { start: "2026-05-15", end: "2026-07-15", cloud_max: 20 }
  - id: ndvi
    op: core/spectral_index@1
    inputs: [bands.nir, bands.red]
    params: { index: ndvi }
  - id: mean_ndvi
    op: core/zonal_stats@1
    inputs: [ndvi, plot]
    params: { stat: mean }
```

Click `ndvi` to see the field image by image. Click `mean_ndvi` and open **Chart** to see the curve.
Swap Sentinel-2 for Landsat or HLS and the rest of the chain works the same way: they give the same kind of layer.

## Recipe 2: Any index you can write as a formula

*Answers: a vegetation index the palette does not have by name.*

**Raster calculator** (`core/expr@1`) takes a formula. Each input is named in it by its id, and the
engine checks the units. EVI from the Sentinel-2 bands:

```yaml
  - id: evi
    op: core/expr@1
    inputs: [bands.nir, bands.red, bands.blue]
    params: { expr: "2.5 * (bands.nir - bands.red) / (bands.nir + 6 * bands.red - 7.5 * bands.blue + 1)" }
```

A condition is a formula too: `ndvi > 0.6` gives 1 where the canopy is dense and 0 where it is
thin. For *if this, then that, otherwise that*, use **Conditional** (`core/where@1`).

## Recipe 3: Weather, by the week

*Answers: how much rain fell each week of the last month.*

1. **Polygons**: the field.
2. **Open-Meteo** (or its single-variable steps, such as **Rain**), with `start: now-P30D` and
   `end: now`. The weather is read at the field.
3. **Statistics per period**, with `to: P1W` and `stat: sum`.

```yaml
  - id: rain
    op: openmeteo/rain@1
    inputs: [plot]
    params: { start: "now-P30D", end: "now" }
  - id: rain_week
    op: core/period_stats@1
    inputs: [rain]
    params: { to: P1W, stat: sum }
```

`now-P30D` is always thirty days before now, so the same twin, run next week, answers for next
week. Sum is right for rain; for temperature you would use `mean`, `min` or `max`.

## Recipe 4: Management zones and a prescription

*Answers: three zones of the field by how well the crop grew, and a nitrogen rate for each.*

1. Sentinel-2 and Spectral index as in recipe 1, over the spring.
2. **Cell statistics** (`core/composite@1`) with `stat: p50` makes one map from all the images: each
   pixel's median NDVI.
3. **K-means clustering** (`core/management_zones@1`) with `n: 3` groups the pixels into three zones.
   Zone 1 is the weakest crop, zone 3 the strongest.
4. **Reclassify by table** (`core/reclassify@2`) gives each zone a rate in `kg/ha`. Select it: its
   panel shows the hectares of each zone and the product the field takes.
5. **Zonal statistics** of the NDVI over the zones is a quick check that the split is real.

```yaml
  - { id: season, op: core/composite@1, inputs: [ndvi], params: { stat: p50 } }
  - { id: zones, op: core/management_zones@1, inputs: [season], params: { n: 3 } }
  - id: rate
    op: core/reclassify@2
    inputs: [zones]
    params:
      units: kg/ha
      table: [[null, 1.5, 120], [1.5, 2.5, 90], [2.5, null, 60]]
```

The table has rows `[min, max, value]`: `min` is included, `max` is not, `null` means no limit.
Here zone 1 (below 1.5) gets 120 kg/ha and zone 3 gets 60. The complete twin is the example
`nitrogen_prescription_zones`. To take the rates to the machine, add a **Write file** output after
`rate` (**Add a next step**, Outputs), choose Shapefile, KML or ISOXML and the working width of the
boom, then **Download**.

## Recipe 5: Count things

*Answers: how many trees are in the field.*

There is no "count trees" step, because counting depends on the tree, the image and the method.
One way to wire it, on the Spanish aerial photograph:

1. **PNOA orthophotos**, once for each colour band (red, green, blue).
2. **Raster calculator**: a crown index, 1 where a pixel is dark and green.
3. **Focal statistics** (`core/focal@1`): the crowns smoothed over about a crown's width, so each
   crown becomes one hill.
4. **Local maxima** (`core/peaks@1`): 1 at the top of each hill.
5. **Zonal statistics** with `stat: sum` over your field: the number of tops, which is the count.

This chain is the built-in flow **Count trees** (`agrotwin/count_trees@1`): open it from the
*Flows* section of the palette to see it as one box, then open the box to see its steps.

## Recipe 6: A number you change often

If a threshold or a date appears in several places, make it a **setting step**.

1. Add **Number** (`core/number@1`) with `value: 0.6`.
2. In another step's setting, instead of typing a value choose the Number step. In the file this
   is `{ from: dense_threshold }`; in the editor, a dashed wire.

Change the Number and everything that reads it follows. **Datetime** and **Enum** do the same for
dates and choices. A **scenario** is a named set of such replacements (see
[Key concepts](02-concepts.md)).

## Recipe 7: Your own code

- A calculation no step does, used in one twin: **Python** (`code/python@1`). The code lives in the
  twin and runs sealed off from your computer, so the twin is still safe to share.
- The same calculation in many twins: write it once as a **function** in `~/agrotwin/functions`, and
  it appears in the palette. See [Plugins](06-plugins.md).

## Tidy and reuse

- **Notes.** Every box has a note field: what this box is for, where its data come from.
- **Group.** Select several boxes and press `Ctrl/⌘ G`: they become one box. Enter it to see inside;
  leave it to go back.
- **Make a flow.** A twin saved with a `flow:` block is a step other twins can use, with the few
  settings you chose to expose.
- **Several twins.** Open another in a new tab with **+**; each tab keeps its own twin.

## When something is red

- Read the message: it says what is wrong and what to write.
- Click the ⓘ of the step for its page: what each input and setting means.
- Look at units: a mm plus a °C is the usual one. **Convert units** fixes units of the same quantity.
- Nothing computes after a change? Press **Run**; boxes that did not change come from the cache.

More in [Troubleshooting](08-troubleshooting.md).

---

Next: **[The steps you can use](04-nodes.md)**.
