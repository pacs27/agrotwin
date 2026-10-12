# Sentinel-1 RTC

`sentinel1/rtc` · sources · Sentinel-1

Radar backscatter of the field at 10 m, one time per pass of the satellite, through cloud.

## What it does

Searches the `sentinel-1-rtc` collection of Microsoft Planetary Computer (a STAC API; its file
URLs are signed with a free token any client gets, no account) for the passes over the field
between `start` and `end`. The data are radiometrically terrain corrected backscatter (gamma
naught, linear power): the share of the radar pulse that comes back, with the effect of slopes
removed.

A time is one pass: the slices of a pass a few seconds apart are mosaicked, but the dawn
(descending) and dusk (ascending) passes of one day are two times, since they see the field from
opposite sides. There is no cloud mask; nodata is only outside the swath and in radar shadow. A
pass once read does not change, so it is cached.

## When to use it

- Following a crop or the soil when optical images are cloudy: growth, flooding, wetting after
  rain or irrigation, harvest dates.
- For greenness or chlorophyll, an optical source (Sentinel-2) is easier to read.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the period searched (UTC), a date or a time before the run (`now-P30D`);
  `end` is included.
- **product** (default `vv`): `vv`, the echo in VV, mostly from soil and stems (wetter soil echoes
  more); `vh`, the echo in VH, mostly from leaves; `vh_vv`, their ratio, which grows with the crop
  and depends less on soil moisture; `rvi`, the radar vegetation index 4 VH / (VV + VH), from about
  0 on bare soil towards 1 under a dense crop.
- **orbit** (default `any`): `ascending` or `descending` keeps one geometry; keep one when
  comparing dates.
- **resolution** (default `10m`), **crs**, **bbox**: the grid.

## Output

A layer, one time per pass: backscatter in linear power without units (`vv`, `vh`), or a ratio
or index without units (`vh_vv`, `rvi`).

## Example

The median VV backscatter of a few weeks, in decibels:

```yaml
- id: vv
  op: sentinel1/rtc@1
  inputs: [field]
  params: { product: vv, start: "2023-04-05", end: "2023-04-28", orbit: descending }
- { id: vv_median, op: core/composite@1, inputs: [vv], params: { stat: p50 } }
- { id: db, op: core/expr@1, inputs: [vv_median], params: { expr: "4.3429 * ln(vv_median)" } }
```

## Limits

- Radar speckle makes single pixels noisy; average over time or space before reading small
  differences.
- Steep slopes facing away from the satellite fall in radar shadow (nodata).
- Wind on water, frozen or very dry soil and row direction all change the echo.

## References

- [Sentinel-1 (Copernicus)](https://sentiwiki.copernicus.eu/web/s1-mission)
- [Sentinel-1 RTC on Microsoft Planetary Computer](https://planetarycomputer.microsoft.com/dataset/sentinel-1-rtc)
