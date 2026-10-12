# Clump

`core/regions` · raster · Sieve / Polygonize (raster to vector)

Each patch of touching pixels of one class becomes a numbered region.

## What it does

The pixels equal to `value` are grouped into patches: two pixels are in one patch when they share
a side (`touch: edges`), or also when they touch at a corner (`touch: corners`). Patches smaller
than `min_area` are dropped. The rest are numbered 1, 2, 3... in the order their first pixel comes
reading the grid row by row from the top left. Every other pixel has no data.

Saved as GeoJSON, the result is one polygon per region (traced by GDAL's polygonize) with its
number and its area in hectares.

## When to use it

- Turning a 1/0 map into objects: each field a boundary model finds, each gap in an orchard, each
  patch of a weed or of a crop in bloom.
- Counting them: the highest number is how many there are (Zonal statistics with `max`), or
  Clump centroids and a `sum` counts those inside a shape.
- Cleaning a class map of specks, with `min_area`.

## Inputs

- **classes**: a map of classes, usually 1 and 0 from a Raster calculator.

## Settings

- **value** (default `1`): the class whose patches become regions.
- **min_area**: the smallest region kept, in square metres (`500m2`); smaller patches are left
  out. Without it every patch is kept, even one pixel.
- **touch** (default `edges`): `edges` joins pixels that share a side; `corners` also joins those
  that meet at a corner, as the pixels of a diagonal line or of a small tree top.

## Output

A map of region numbers (1, 2, ...) on the input's grid, no data outside the regions, without
units.

## Example

The gaps of an orchard as regions of at least 10 m², and how many there are:

```yaml
- id: gaps
  op: core/regions@1
  inputs: [empty_inside]
  params: { value: 1, min_area: 10m2 }
- id: missing_trees
  op: core/zonal_stats@1
  inputs: [gaps, orchard]
  params: { stat: max }
```

## Limits

- Objects that touch on the map become one region: separate them first (a smaller threshold, a
  Local maxima) when they do.
- The numbers depend on where the patches are on the grid, not on what they are: region 3 of one
  date need not be region 3 of another.
