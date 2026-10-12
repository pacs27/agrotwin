# Clip raster by mask layer

`core/mask` · raster · Clip raster by mask layer

A layer kept only inside a shape; outside it, no data.

## What it does

Each pixel whose centre falls outside the shape is set to no data; the others keep their value.
The grid stays the input's: the extent does not shrink, only the pixels outside are emptied. A
points layer is cut the same way: points outside the shape have no data. The units, times and
variable are the input's.

The shape is the second input, or a GeoJSON geometry in WGS 84 written in `boundary` when no shape
is connected (one of the two, not both).

## When to use it

- Keeping a result to the field, a sector or a set of plots before showing it or adding it up.
- Leaving out a headland or a margin: cut with a field shrunk by a negative Buffer.
- A statistic of one zone does not need a cut first: Zonal statistics over the shape reads only
  the pixels inside it.

## Inputs

- **layer**: a layer on a grid, or points, with a CRS.
- **shape**: the shape to keep (a field, a buffer, a union of plots).

## Settings

- **boundary**: the shape as GeoJSON in WGS 84, when no shape is connected.

## Output

A layer on the input's grid (or the input's points), with no data outside the shape.

## Example

Erosion risk classes, kept to the plot:

```yaml
- id: risk_around
  op: core/reclassify@1
  inputs: [ls]
  params: { table: [[null, 2, 1], [2, 6, 2], [6, null, 3]] }
- { id: risk, op: core/mask@1, inputs: [risk_around, plot] }
```

## Limits

- A pixel is in or out by its centre: on a coarse grid, a narrow shape may keep few pixels or
  none.
