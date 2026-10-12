# Open-Meteo

`openmeteo/daily` · sources · Open-Meteo

Daily weather at the field, past days and the forecast: reference evapotranspiration, rain and the
day's highest and lowest temperature, each an output.

## What it does

Asks Open-Meteo for the daily values at the centre of the field and spreads them over every pixel
of it. Past days come from the historical API (ERA5 reanalysis and its successors, back to 1940,
a few days behind); the last week and the next 15 days come from the forecast API, and a day the
historical API does not have yet is taken from the forecast. Each day is one time of the layer,
at 00:00 UTC; a day neither has is nodata.

Only the outputs something reads are downloaded. Answers change as forecasts become observations,
so this step is not cached: each run asks again.

## When to use it

- Water balance and irrigation scheduling: crop water use is `et0` times a crop coefficient,
  less the `rain`.
- Frost and heat alerts from `tmin` and `tmax`, for the coming days.
- For decades of history or places where you want an independent source, NASA POWER is another
  option.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the days read (UTC), a date, a Date setting wired in, or a time before the
  run (`now-P60D`, `now`); `end` is included and may be in the next 15 days.
- **resolution** (default `10m`), **crs**, **bbox**: the grid the values are spread on.

## Output

- **et0**: FAO-56 reference evapotranspiration, in `mm/d`.
- **rain**: the day's precipitation, in `mm`.
- **tmax**: the day's highest air temperature at 2 m, in °C (`Cel`).
- **tmin**: the day's lowest air temperature at 2 m, in °C (`Cel`).

Each is one value per day, the same over the whole field. Another step reads an output as
`<id>.<output>`, e.g. `weather.et0`.

## Example

The last 60 days of weather, and the crop's water use from it:

```yaml
- id: weather
  op: openmeteo/daily@1
  inputs: [field]
  params: { start: "now-P60D", end: "now" }
- { id: kc, op: core/const@1, params: { value: 0.5, units: "1" } }
- { id: etc, op: core/expr@1, inputs: [weather.et0, kc], params: { expr: "weather.et0 * kc" } }
```

## Limits

- One value for the whole field, from a weather model's grid, much coarser than a farm: it does
  not see the differences within it, nor a local storm a rain gauge catches.
- Forecast days are a forecast; past days are revised as the historical data arrive.

## References

- [Open-Meteo](https://open-meteo.com)
- [Open-Meteo historical weather API](https://open-meteo.com/en/docs/historical-weather-api)
- Free, CC BY 4.0 data; no key or account needed.
