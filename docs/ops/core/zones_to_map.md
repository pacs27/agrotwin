# Rasterize zone values

`core/zones_to_map` · raster · Join attributes by field value + Rasterize

Paints each zone with its own value from a per-zone result.

## What it does

Takes a per-zone result (one value per zone, from Zonal statistics) and the zones it was computed
over, and gives every pixel of the zones' grid the value of its zone. Pixels with no zone, or
whose zone has no value, have no data. The result keeps the per-zone result's variable and
units, and its times when it has several.

## When to use it

- Seeing a per-zone number as a map: the mean NDVI of each management zone, the dose of each.
- Computing on with a per-zone value pixel by pixel: dividing each zone's weekly need by the
  passes of a machine in a Raster calculator, comparing a probe with its zone's median.

## Inputs

- **per_zone**: a per-zone result, as Zonal statistics gives.
- **zones**: the map of labels it was computed over, without units.

## Output

A map on the zones' grid, in the units of the per-zone result, each pixel its zone's value.

## Example

The weekly water need of each zone, back on the map, then split over the passes of a week:

```yaml
- id: need_by_zone
  op: core/zonal_stats@1
  inputs: [need, zones]
  params: { stat: mean }
- id: zone_need
  op: core/zones_to_map@1
  inputs: [need_by_zone, zones]
- id: pass_depth
  op: core/expr@1
  inputs: [zone_need, passes]
  params: { expr: "zone_need / passes" }
```

## Limits

- The zones must be the label map the per-zone result was computed over; another map with the
  same numbers paints the wrong values.
- It takes no settings.
