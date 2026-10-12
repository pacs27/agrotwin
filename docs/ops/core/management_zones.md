# K-means clustering

`core/management_zones` · raster · K-means clustering

Splits the field into `n` zones of pixels that behave alike, from one or more maps.

## What it does

Pixels are grouped by k-means over the values of all the connected maps:

- Only pixels where every map has a value take part; the others have no data.
- Each map is standardized (minus its mean, divided by its standard deviation), so its units do
  not weigh; a map that does not vary counts for nothing.
- The first centre is the pixel nearest the mean, each next one the pixel farthest from those
  chosen so far. There is no randomness: the same maps always give the same zones.
- Pixels move to their nearest centre and the centres to the mean of their pixels, until no pixel
  changes zone (at most 100 rounds).
- Zones are numbered 1 to `n` from the lowest values to the highest: zone 1 is where the maps are
  lowest.

## When to use it

- Management zones for variable-rate seeding, fertilizing or irrigation, from the vigour of past
  seasons, a yield map, elevation or soil conductivity.
- Placing probes or samples, one per zone.
- For zones set by fixed thresholds instead (NDVI below 0.4, 0.4 to 0.6...), Reclassify by table.

## Inputs

- **layer**: one or more maps on pixels, in any units; they are brought to one grid.

## Settings

- **n** (default `3`): the number of zones, 2 to 20. Three (low, medium, high) is usual; more
  zones than a machine can apply add nothing.

## Output

A map of zone numbers 1 to `n` on the inputs' common grid, without units; no data where a map has
none.

## Example

Three zones from the season's vigour, and the mean NDVI of each:

```yaml
- id: zones
  op: core/management_zones@1
  inputs: [season]
  params: { n: 3 }
- id: zone_ndvi
  op: core/zonal_stats@1
  inputs: [season, zones]
  params: { stat: mean }
```

## Limits

- The zones follow the values, not the field's shape: a zone may be many scattered patches.
  Smooth the maps first (Focal statistics) for compact zones.
- Give maps of one time each, such as Cell statistics over a season, so each pixel is described once.
- It needs at least `n` pixels with different values; asking for more zones than that is an
  error.
- Points are refused: put them on a grid first with Interpolation.
