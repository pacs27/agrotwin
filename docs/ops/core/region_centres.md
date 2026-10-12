# Clump centroids

`core/region_centres` · raster · Centroids (after Polygonize)

A 1 at the middle of each region and 0 everywhere else.

## What it does

For each region (the pixels that hold one number, as Clump numbers them) it finds the mean
position of its pixels and marks the region's own pixel nearest to it. The mark is always inside
the region, whatever its shape (a ring or a crescent too); when two pixels are equally near, the
first in reading order wins. Every other pixel is 0, those without data included, so a sum over
any area counts the regions whose centre falls in it.

## When to use it

- One point per object, to count objects inside a plot without counting twice those that cross
  its edge: Zonal statistics with `sum` over the plot.
- Placing one mark per tree top, patch or field found by Clump.

## Inputs

- **regions**: a map of region numbers, as Clump makes.

## Output

A map of 1 at one pixel of each region and 0 elsewhere, on the input's grid, without units.

## Example

Tree tops found as patches, one point each, counted in the plot:

```yaml
- id: patches
  op: core/regions@1
  inputs: [is_top]
  params: { value: 1, touch: corners }
- id: tree_tops
  op: core/region_centres@1
  inputs: [patches]
- id: trees
  op: core/zonal_stats@1
  inputs: [tree_tops, plot]
  params: { stat: sum }
```

## Limits

- The centre is a pixel: it is as precise as the grid.
- A label map whose numbers repeat in separate places (zone 1 in two corners) gives one centre for
  both; number patches with Clump first.
