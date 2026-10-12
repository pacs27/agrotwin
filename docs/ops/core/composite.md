# Cell statistics

`core/composite` · raster · Cell statistics

One map with no time out of every step of a layer: each pixel the statistic of its values.

## What it does

For each pixel, the values of every step that are not nodata are reduced to one by `stat`: the
mean, the lowest, the highest or a percentile (the median is `p50`; a percentile between two
values is interpolated between them). A pixel with no value at any step has no data. The result
has no time and applies at every time; units and variable stay the input's.

Since clouds and shadows are nodata in a masked satellite series, the median of a period's images
is a cloud-free picture of it.

## When to use it

- A cloud-free image of a month or a season from a satellite series.
- The peak of a season per pixel: `max`, or `p90` to leave out stray high values.
- A step that takes a single image, after a source that gives many.
- A value per week, month or year (time kept) is Statistics per period.

## Inputs

- **layer**: a layer over time, on a grid or at points, any units.

## Settings

- **stat** (default `p50`): `mean`, `min`, `max`, or a percentile `p1` to `p99`.

## Output

A layer with no time on the input's grid or points, in the input's units.

## Example

The crop at its greenest in a period, leaving out the highest tenth of the passes:

```yaml
- id: july
  op: core/composite@1
  inputs: [ndvi]
  params: { stat: p90 }
```

## Limits

- Each pixel is reduced over its own clear steps: where few passes were clear, its value rests on
  those few.
- Residual clouds or shadows left unmasked pull the `mean`, `min` and `max`; a percentile resists
  them better.
