# Your first twin

A step-by-step walk through the editor with pictures. You will open a real maize field, run it,
look at its NDVI on the map and as a curve, read what each step does, and find the step you
want to add next. It takes about ten minutes, plus a wait of one or two minutes the first time
the satellite images download.

Not installed yet? Follow [Quick start, step 1](../QUICKSTART.md#1-install), then type `agrotwin`.
The editor opens at http://127.0.0.1:8765.

## 1. Open an example

Click the **+** beside the twin tabs (or the twin's name in the top bar) and pick
`ndvi_mean_per_image` under **Examples**. Or open it straight from the address bar:
`http://127.0.0.1:8765/?twin=ndvi_mean_per_image`

![The editor with the example open: the palette on the left, the graph of five steps at the top, the field on a satellite map below and the twin's page on the right](../images/tutorial-1-open.webp)

- **Top left, the palette.** Every step you can add, grouped by what it does: inputs, sources,
  raster, and so on. The search box and the tags under it find a step by what you want to do.
- **Top centre, the graph.** One box per step, wired together. Here: the field (`plot`), the
  Sentinel-2 images (`ndvi_bands`), the index (`ndvi`), its mean over the field (`mean_ndvi`) and
  the dense-canopy mask (`dense`).
- **Bottom centre, the tabs.** **Map**, **Chart**, **Console** and **Docs**.
- **Right, the inspector.** The selected step's settings, or the twin's page when nothing is
  selected.

An example is never changed on disk. The **Example, not saved** tag reminds you; **Save** keeps
your own copy in `~/agrotwin`.

## 2. Run it

Press **Run**. Each box computes in turn and shows a progress bar while it works. The first
run downloads the Sentinel-2 scenes for the field; a second run is instant, because results are
cached.

![The graph after the run: every box shows its result, a thumbnail of the images, a thumbnail of the NDVI and the field's mean, 0.766](../images/tutorial-2-run.webp)

When it finishes, every box shows its result inside it: a thumbnail for an image, a big number
for a statistic, a small curve for a series. The status bar at the bottom says how long it took.

## 3. See a result on the map

Click the `ndvi` box. The map draws it over the field, and a legend appears with a **time
slider**: drag it to move through the dates, one image per pass of the satellite.

![The ndvi step selected: its settings on the right and the field coloured from red to green on the map, with the date slider and opacity control](../images/tutorial-3-map.webp)

The inspector shows the step's settings. Change **Index** or **Colours** and press **Compute
again** to see the result change. **Add a next step** (and the chips above it) lists the steps
that accept this result as input.

## 4. See it over time

Click the `mean_ndvi` box and open the **Chart** tab. One number per image becomes a curve; the
shaded band is where most of the field's pixels lie.

![The Chart tab: the field's mean NDVI rising from about 0.15 in May to 0.77 in early July, with the spread of the field shaded around it](../images/tutorial-4-chart.webp)

The crop is bare soil in May (NDVI near 0.15) and a closed canopy by July (0.77). The shaded band
narrowing and widening tells you how uniform the field is. Click or drag on the chart to choose
the day; the map follows.

## 5. Learn what a step does

Click the ⓘ beside a step's name in the inspector. Its page opens in the **Docs** tab: what it
does, when to use it, its inputs, settings and outputs, an example, and the example twins that
use it.

![The Docs tab showing the Zonal statistics step: the twins that use it as small diagrams, then what it does, its inputs and settings](../images/tutorial-5-docs.webp)

The same pages are on disk in [`docs/ops/`](../ops/README.md), and `agrotwin ops` lists them in the
terminal.

## 6. Add your own steps

Type what you want in the palette's search box, here `index`. Every step whose name, sector or
description matches is listed, from every source.

![The palette filtered by the word index: sources, raster steps such as Spectral index and Wetness index, and more](../images/tutorial-6-palette.webp)

Drag a step onto the graph, or select a box and use **Add a next step**. Then wire an output
port to the input port of the box that should read it. While you build, the engine checks every
step (units, grids, dates, settings) and marks a wrong one at once with what to write instead,
before anything is downloaded.

To draw your own field instead of the example's, press **New**, click the corners of your field on
the map and press `Enter`. A **Polygons** step appears: your field. Then add **Sentinel-2** and
**Spectral index** as above. [Quick start, step 3](../QUICKSTART.md#3-build-your-first-twin) lists
every setting.

## Where to next

- **[Key concepts](02-concepts.md)**: what a twin, a layer, a unit and a flow are, in plain words.
- **[Build your own twin](03-build-a-twin.md)**: draw your field and make a prescription, a rain
  alert or a water balance, one step at a time.
- **[The steps you can use](04-nodes.md)**: every box in the palette, by sector.
