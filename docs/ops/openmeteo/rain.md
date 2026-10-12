# Rain

`openmeteo/rain` · sources · Open-Meteo

The precipitation of each day at the field, in mm.

## What it does

Asks Open-Meteo for the daily precipitation at the centre of the field and spreads it over every
pixel of it. Past days come from the historical API (ERA5 reanalysis and its successors, back to
1940, a few days behind); the last week and the next 15 days from the forecast API, which also
fills days the historical API does not have yet. Each day is one time at 00:00 UTC; a day neither
has is nodata.

Answers change as forecasts become observations, so this step is not cached.

### Versions

- `openmeteo/rain@1` still runs, but Open-Meteo (`openmeteo/daily@1`) replaces it: the same value
  as its `rain` output, beside evapotranspiration and temperatures from one step.

## When to use it

- The rain term of a water balance, rain totals over a season, or a forecast of rain before
  spraying or irrigating.
- In a new twin, use Open-Meteo (`openmeteo/daily@1`) and connect its `rain` output.
- Where a rain gauge stands in the field, its readings are closer to the truth.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the days read (UTC), a date or a time before the run (`now-P30D`, `now`);
  `end` is included and may be in the next 15 days.
- **resolution** (default `10m`), **crs**, **bbox**: the grid the value is spread on.

## Output

A layer in `mm`, one time per day, the same value over the whole field.

## Example

Rain since April:

```yaml
- id: rain
  op: openmeteo/rain@1
  inputs: [grove]
  params: { start: "2026-04-01T00:00:00Z", end: "now" }
```

## Limits

- One value for the whole field, from a weather model's grid: a local storm may be missed or
  spread too wide.
- It is all precipitation of the day, rain and melted snow alike.

## References

- [Open-Meteo](https://open-meteo.com)
- Free, CC BY 4.0 data; no key or account needed.
