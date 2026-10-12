# Union

`core/union` · vector · Union / Dissolve

One shape out of two or more.

## What it does

The areas of all the connected shapes joined into one with GEOS: where they overlap the overlap
counts once, and shapes that touch or overlap merge into one polygon. Shapes apart from each other
stay separate polygons of one `MultiPolygon`.

## When to use it

- Several plots farmed or irrigated together, read as one area: one satellite download, one
  Zonal statistics.
- The area around several things at once: a field grown by a Buffer and a pipe grown by another,
  joined to fetch the terrain under both.
- For what two shapes share, or one without the other, Intersection and Difference fit better.

## Inputs

- **shape**: two or more shapes made of areas. Grow points or lines into areas first with
  Buffer.

## Output

A shape (polygons in WGS 84), without values or units.

## Example

A farm of three paddocks, and NDVI over all of them:

```yaml
- id: farm
  op: core/union@1
  inputs: [north_paddock, west_paddock, east_paddock]
- id: ndvi_bands
  op: sentinel2/l2a@2
  inputs: [farm]
  params: { start: "2026-06-28", end: "2026-07-11", cloud_max: 40 }
```

## Limits

- Areas only: points and lines are refused.
- The parts of the result are not labelled: to keep a value per plot, keep the plots apart and
  use a label map as zones.
