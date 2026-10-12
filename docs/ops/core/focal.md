# Focal statistics

`core/focal` · raster · r.neighbors

Each pixel becomes a statistic of the square window around it.

## What it does

For every pixel, the window of `radius` pixels on each side (1 is 3 x 3, 2 is 5 x 5) is read and
reduced to one number by `stat`: its mean, lowest, highest, sum, median, standard deviation or
range (highest less lowest). Pixels with no data inside the window are skipped, and at the edge of
the grid the window holds only the pixels inside it. Each time step is worked out on its own.

The result keeps the input's units. A spread (`std`) or a `range` is a difference, not a value of
the quantity, so the result is no longer the input's catalog variable; for temperatures in `Cel`
they are refused and the layer must be converted to `K` first.

## When to use it

- Smoothing a noisy map: `mean` or `median`.
- What surrounds each pixel: the share of crown around it (`mean` of a 1/0 layer), the highest
  value nearby (`max`) before finding peaks, or whether every pixel nearby passes (`min` of 1/0).
- Texture and edges: `std` or `range`.
- The single highest pixels of a map are Local maxima.

## Inputs

- **layer**: a layer on a grid, in any units.

## Settings

- **stat** (default `mean`): `mean`, `min`, `max`, `sum`, `median`, `std` or `range`.
- **radius** (default `1`): pixels on each side of the centre, 1 to 64. The window is
  `2 * radius + 1` pixels across, so its size on the ground depends on the pixel size.

## Output

A layer on the input's grid and times, in the input's units.

## Example

The share of canopy in the 3 x 3 pixels around each pixel; 0 means no crown nearby:

```yaml
- id: canopy_around
  op: core/focal@1
  inputs: [canopy]
  params: { stat: mean, radius: 1 }
- id: empty
  op: core/expr@1
  inputs: [canopy_around]
  params: { expr: "canopy_around == 0" }
```

## Limits

- The window is a square, not a disc.
- `sum` keeps the input's units: it adds the values, not values times areas.
