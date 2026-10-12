# Zonal statistics

`core/zonal_stats` · raster · Zonal statistics

One number per zone: a statistic of the values that fall in it.

## What it does

The values and the zones are brought to one grid, and every pixel with a value and a zone adds
its value to that zone; pixels with no data in either are left out. The zones are a map of labels
(zone numbers, rounded to whole numbers), or a shape, which is one zone: the pixels inside it.
Then the statistic is taken over each zone's values.

A layer with several times gives one value per zone at each time: the mean NDVI of a plot on
every clear pass, for example.

The statistics:

- `mean`, `sum`, `min`, `max`, in the units of the values.
- `count`: how many pixels have a value, without units.
- `cu`: Christiansen's coefficient of uniformity, `100 (1 - mean absolute deviation / mean)`, in
  %; how evenly a depth of water is spread.
- `p1` to `p99`: a percentile (`p50` the median).

## When to use it

- The mean yield or NDVI of each management zone, of each plot, of a whole field.
- Counting things marked with 1 on a map (tree tops, gaps) inside a plot, with `sum`.
- For one value per week or month instead of per zone, Statistics per period.

## Inputs

- **values**: a map in any units.
- **zones**: a map of labels without units (Clump, K-means clustering), or a shape as one zone.

## Settings

- **stat**: the statistic. By default the one the catalog gives the variable over an area (its
  `cell_methods`, `mean` for most); a layer with no variable needs it set.
- **boundary**: the one zone as GeoJSON in WGS 84, written in place of a connected zones input.

## Output

A per-zone result: one value per zone (per time, when the values have several), in the units
the statistic gives. Selected in the editor it lists each zone's value; Rasterize zone values
puts it back on the map.

## Example

The trees counted in a plot, from a map of 1 at each tree top:

```yaml
- id: trees
  op: core/zonal_stats@1
  inputs: [tree_tops, plot]
  params: { stat: sum }
```

## Limits

- The result has no pixels: a step that needs a map takes it through Rasterize zone values.
- Small zones on a coarse grid hold few pixels; their statistic is rough.

## References

- Christiansen, J. E. (1942). Irrigation by sprinkling. University of California Agricultural
  Experiment Station, Bulletin 670.
