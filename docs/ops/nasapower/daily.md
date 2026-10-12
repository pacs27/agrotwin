# NASA POWER

`nasapower/daily` · sources · NASA POWER

Daily weather at the field from 1981 to a few days ago: temperatures, rain, sunlight, humidity and
wind, each an output.

## What it does

Asks NASA POWER's daily point API (agroclimatology community) for the days between `start` and
`end` at the centre of the field, and spreads each value over every pixel of it. The weather
comes from the MERRA-2 / GEOS-IT reanalysis on a grid of about 0.5° x 0.625°, the sunlight from
CERES / FLASHFlux at 1°. Days are POWER's (local solar time); each is one time of the layer at
00:00 UTC.

The last days are not published yet (two or three for the weather, about a week for the sun);
those trailing days are left out, and a missing day in between is nodata. Only the outputs
something reads are downloaded. Recent values are revised, so this step is not cached.

### Versions

- `@1` gives one variable, chosen with `product` (`air_temperature` by default).
- `@2` gives every variable as its own output and has no `product`.

## When to use it

- Long histories: comparing a season with past ones, climate normals, anomalies.
- Places without a nearby station, anywhere on Earth.
- For the coming days or for detail within a region, Open-Meteo is finer and has a forecast.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the days read (UTC), a date or a time before the run (`now-P1Y`, `now`);
  `end` is included. The first day is 1981-01-01.
- **resolution** (default `10m`), **crs**, **bbox**: the grid the values are spread on.

## Output

- **air_temperature**: the day's mean air temperature at 2 m, in °C (`Cel`).
- **tmax**, **tmin**: the day's highest and lowest air temperature at 2 m, in °C.
- **rain**: the day's precipitation, in `mm`.
- **solar_radiation**: the sunlight reaching the ground in the day, in `MJ/m2/d`.
- **relative_humidity**: the day's mean relative humidity at 2 m, in `%`.
- **wind_speed**: the day's mean wind speed at 2 m, in `m/s`.

Each is one value per day, the same over the whole field; another step reads it as
`<id>.<output>`.

## Example

The rain of a season, totalled:

```yaml
- id: power
  op: nasapower/daily@2
  inputs: [field]
  params: { start: "2025-01-01", end: "2025-06-30" }
- { id: season_rain, op: core/period_stats@1, inputs: [power.rain], params: { to: P1Y, stat: sum } }
```

## Limits

- A cell of about 50 km: it says nothing about differences within a farm or a valley, and
  mountain or coastal fields may differ a lot from it.
- Rain from a reanalysis is less reliable than temperature, especially for single storms.

## References

- [NASA POWER](https://power.larc.nasa.gov)
- Public NASA data; no key or account needed.
