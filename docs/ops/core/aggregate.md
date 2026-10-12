# Zonal statistics (general)

`core/aggregate` · raster · Zonal statistics

A statistic per zone (`dim: space`) or per period (`dim: time`), from one general step.

## What it does

With `dim: space` and `to: zones` it is Zonal statistics: the values of each zone, a map of labels
or a shape as one zone, reduced to one number (`[values, zones]`). With `dim: time` and `to` a
period (`P1W`, `P1M`) it is Statistics per period: pixel by pixel, the steps of each period
reduced to one (`[values]`).

The statistics are `mean`, `sum`, `min`, `max`, `count` (without units), `cu` (Christiansen's
uniformity, %) and the percentiles `p1` to `p99`. Without `stat`, the catalog's statistic for the
variable is used.

### Versions

`core/aggregate@1` is replaced by two single-purpose steps that run the same code:
`core/zonal_stats@1` (`dim: space`) and `core/period_stats@1` (`dim: time`). New twins use those;
this one keeps reading the twins that already have it.

## When to use it

- Reading an existing twin that uses it.
- For a new twin, Zonal statistics or Statistics per period.

## Inputs

- **values**: a map in any units.
- **zones** (`dim: space` only): a map of labels without units, or a shape as one zone.

## Settings

- **dim** (required): `space` (per zone) or `time` (per period).
- **to** (required): `zones` for `dim: space`; for `dim: time` the period as an ISO 8601 duration
  (`PT1H`, `P1D`, `P1W`, `P1M`, `P1Y`).
- **stat**: the statistic; by default the catalog's for the variable.
- **boundary**: the one zone as GeoJSON in WGS 84, in place of a connected zones input
  (`dim: space`).

## Output

With `dim: space`, a per-zone result, one value per zone. With `dim: time`, a map with one step
per period. Units are the values' (`%` for `cu`, none for `count`).

## Example

The mean irrigation of each management zone, and the weekly total of a daily need:

```yaml
- id: irrigation_by_zone
  op: core/aggregate@1
  inputs: [irrigation, zones]
  params: { dim: space, to: zones, stat: mean }
- id: need
  op: core/aggregate@1
  inputs: [irrigation]
  params: { dim: time, to: P1W, stat: sum }
```

## Limits

- `dim: space` takes exactly two inputs (or one and `boundary`), `dim: time` exactly one.
- A per-zone result cannot be aggregated again; put it back on the map with Rasterize zone values
  first.
