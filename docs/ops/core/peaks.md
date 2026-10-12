# Local maxima

`core/peaks` · raster · Local minima and maxima

Marks with 1 each pixel that is the highest around it, 0 elsewhere.

## What it does

A pixel is a peak when no pixel within `radius` (a disc; 1 is the 8 neighbours) is higher and its
value is not below `min`. A flat top, equal pixels joined to each other, is one peak at its first
pixel in reading order, when it fits within `radius`. Pixels with no data stay without data.

## When to use it

- Finding the tops of things in a height or intensity map: tree crowns in a canopy height model,
  hot spots in a temperature map.
- Counting them: Zonal statistics with `sum` over a shape adds the 1s.

## Inputs

- **layer**: a layer whose highs mean something, in any units.

## Settings

- **radius** (default `1`): pixels around a peak that it must be the highest of. About half the
  distance between two neighbouring objects; too small finds several peaks per object, too large
  merges neighbours.
- **min**: the lowest value a peak may have, in the layer's units (`2` for objects above 2 m).

## Output

A layer of 1 at each peak and 0 elsewhere, on the input's grid, without units.

## Example

Tree tops from a LiDAR canopy height model, counted over a plot:

```yaml
- id: tops
  op: core/peaks@1
  inputs: [chm]
  params: { radius: 3, min: 2 }
- id: count
  op: core/zonal_stats@1
  inputs: [tops, plot]
  params: { stat: sum }
```

## Limits

- The right `radius` depends on the pixel size: the same objects need a larger radius on a finer
  grid.
- Touching crowns of the same height may give one peak for two objects.
