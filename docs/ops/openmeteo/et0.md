# Reference ET (ET0)

`openmeteo/et0` · sources · Open-Meteo

The FAO-56 reference evapotranspiration of each day at the field, in mm per day.

## What it does

Asks Open-Meteo for the daily reference evapotranspiration at the centre of the field and spreads
it over every pixel of it. Reference evapotranspiration is the water a well-watered short grass
would lose in a day with that weather (FAO-56 Penman-Monteith). Past days come from the historical
API (ERA5 reanalysis and its successors, back to 1940, a few days behind); the last week and the
next 15 days from the forecast API, which also fills days the historical API does not have yet.
Each day is one time at 00:00 UTC; a day neither has is nodata.

Answers change as forecasts become observations, so this step is not cached.

### Versions

- `openmeteo/et0@1` still runs, but Open-Meteo (`openmeteo/daily@1`) replaces it: the same value
  as its `et0` output, beside rain and temperatures from one step.

## When to use it

- Crop water use: `et0` times a crop coefficient gives the crop's evapotranspiration.
- In a new twin, use Open-Meteo (`openmeteo/daily@1`) and connect its `et0` output.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the days read (UTC), a date or a time before the run (`now-P30D`, `now`);
  `end` is included and may be in the next 15 days.
- **resolution** (default `10m`), **crs**, **bbox**: the grid the value is spread on.

## Output

A layer in `mm/d`, one time per day, the same value over the whole field.

## Example

Reference evapotranspiration since April:

```yaml
- id: et0
  op: openmeteo/et0@1
  inputs: [grove]
  params: { start: "2026-04-01T00:00:00Z", end: "now" }
```

## Limits

- One value for the whole field, from a weather model's grid: no differences within a farm.
- It describes a reference grass, not the crop; the crop coefficient does the rest.

## References

- [Open-Meteo](https://open-meteo.com)
- [FAO Irrigation and Drainage Paper 56](https://www.fao.org/3/x0490e/x0490e00.htm)
- Free, CC BY 4.0 data; no key or account needed.
