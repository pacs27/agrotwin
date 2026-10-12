# Clamp

`core/clip` · raster · Raster calculator (min / max)

The layer with its values kept between a lowest and a highest one.

## What it does

Every value below `min` becomes `min`, every value above `max` becomes `max`, and the rest stay as
they are. Either bound may be left out to limit only one side. Pixels or points with no data stay
without data. The variable and units of the layer do not change.

## When to use it

- Keeping a result within what is physically possible: a canopy cover from a regression between 0
  and 100 %, a dose never below zero.
- Capping what a machine or a rule allows: at most 24 hours of irrigation a day, a rate at most
  200 kg/ha.
- To set the values outside a range to no data instead, use a Raster calculator with `where`.

## Inputs

- **layer**: a map or points, in any units.

## Settings

- **min**: the lowest value, in the layer's units.
- **max**: the highest value, in the layer's units.

At least one of them is needed, and `min` may not be above `max`.

## Output

A layer like the input, on its grid or points and in its units, with values within the bounds.

## Example

Canopy cover from NDVI, a linear fit that can fall below 0 or rise above 100 %:

```yaml
- id: cover_from_ndvi
  op: core/expr@1
  inputs: [ndvi, slope, offset]
  params: { expr: "slope * ndvi - offset" }
- id: seen_cover
  op: core/clip@1
  inputs: [cover_from_ndvi]
  params: { min: 0, max: 100 }
```

## Limits

- The bounds are plain numbers in the layer's units; to limit by another layer, use a Raster
  calculator with `min()` and `max()`.
- Clamping hides values out of range rather than flagging them: check the input first if they
  mean an error upstream.
