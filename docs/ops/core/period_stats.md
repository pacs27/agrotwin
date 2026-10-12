# Statistics per period

`core/period_stats` · raster · statistics over time

A statistic of the steps in each period `to`, pixel by pixel.

## What it does

The steps of the layer are grouped into calendar periods of `to` (UTC): weeks from Monday, months
from the 1st, years from 1 January, and a day or less in whole periods from midnight (`PT6H` is
00-06, 06-12...).
For each period and each pixel, the values that are not nodata are reduced to one by `stat`; a
pixel with no value in a period has no data there (0 for `count`). The result has one step per
period, at the period's start, and its frequency is `to`.

The statistic keeps the input's units, except `count` (no units) and `cu`, Christiansen's
uniformity coefficient, in `%`. Without `stat`, the catalog's `cell_methods` over time for the
variable is used (a sum for rain, a mean for temperature); a layer the catalog says nothing of
needs `stat`.

## When to use it

- Weekly rain or evapotranspiration from daily values, the monthly mean temperature, a season's
  total per pixel (`P1Y`).
- Counting events per period: the `sum` of a 1/0 layer (frost nights per week).
- One map for a whole run, with no time left, is Cell statistics (`core/composite`); a total that
  grows step by step is a running total.

## Inputs

- **values**: a layer with a frequency (a time series on a grid or at points), any units.

## Settings

- **to**: the period, an ISO 8601 duration longer than the input's frequency (`P1W`, `P1M`,
  `P1Y`).
- **stat**: `mean`, `sum`, `min`, `max`, `count`, `cu`, or a percentile `p1` to `p99`; by default
  the catalog's for the variable.

## Output

A layer on the input's grid or points with one step per period, in the input's units (`1` for
`count`, `%` for `cu`).

## Example

The irrigation of each month and of the whole season, per pixel:

```yaml
- id: monthly_irrigation
  op: core/period_stats@1
  inputs: [gross_irrigation]
  params: { to: P1M, stat: sum }
- id: season_irrigation
  op: core/period_stats@1
  inputs: [gross_irrigation]
  params: { to: P1Y, stat: sum }
```

## Limits

- `to` must be coarser than the input's frequency; going to shorter steps is a resample.
- The first and last periods hold only the steps the input has: a run that starts mid-month gives
  a partial first month.
- `sum` adds the values as they are: a rate (`mm/d`) summed over days is not a depth until it is
  multiplied by a day.

## References

- [CF conventions: cell methods](https://cfconventions.org/Data/cf-conventions/cf-conventions-1.11/cf-conventions.html#cell-methods)
