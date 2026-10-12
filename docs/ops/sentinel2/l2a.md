# Sentinel-2

`sentinel2/l2a` · sources · Sentinel-2

The surface reflectance of every Sentinel-2 band over the field, one time per day the satellites
passed; pixels under cloud are left empty.

## What it does

Searches the Sentinel-2 Level-2A catalog on Earth Search (a public STAC API over AWS open data)
for the scenes over the field between `start` and `end`, and keeps those whose tile is no cloudier
than `cloud_max`. The scenes of one day make one time of the layer: when a pass falls on two
tiles both are read and the first with a value wins. Only the field's window of each band is read,
scaled to reflectance (0 to about 1) and warped onto the field's grid.

With `mask: clouds` the scene's own classification band decides which pixels are clear ground:
cloud, cloud shadow, thin cirrus, saturated and missing pixels become nodata. A scene once read
does not change, so it is cached.

### Versions

- `@1` gives one layer, a band or a ready index (`ndvi` by default), chosen with `product`.
- `@2` gives every band as its own output and has no `product`; an index is a Spectral index step
  over the bands it needs.

## When to use it

- Crop vigour, cover, water in the leaves or burned area, through an index or a formula on the
  bands, at 10 to 20 m every few days.
- Under persistent cloud, radar (Sentinel-1) still sees the field.
- For single trees or rows, the pixel is too coarse: an aerial photograph or LiDAR fits better.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **start**, **end**: the period searched (UTC), a date or a time before the run (`now-P30D`);
  `end` is included.
- **resolution** (default `10m`): the pixel size. The 20 m bands are resampled to it.
- **cloud_max** (default `100`): scenes with more cloud than this over their whole tile, in %,
  are left out. A lower value means fewer, clearer dates.
- **mask** (default `clouds`): `none` keeps every pixel, for a step that finds clouds itself.
- **crs**, **bbox**: the grid, when there is no field shape.

## Output

One output per band, each a reflectance without units, one time per day of acquisition:
`blue` (B02), `green` (B03), `red` (B04), `rededge1` (B05), `rededge2` (B06), `rededge3` (B07),
`nir` (B08), `nir08` (B8A), `swir16` (B11), `swir22` (B12). B05 to B07, B8A, B11 and B12 are
20 m bands; the others are 10 m. Only the outputs something reads are downloaded.

## Example

NDVI of the field over a month, and its median as one cloud-free map:

```yaml
- id: s2
  op: sentinel2/l2a@2
  inputs: [field]
  params: { start: "2025-07-01", end: "2025-07-31", cloud_max: 20 }
- { id: ndvi, op: core/spectral_index@1, inputs: [s2.nir, s2.red], params: { index: ndvi } }
- { id: july, op: core/composite@1, inputs: [ndvi], params: { stat: p50 } }
```

## Limits

- The two satellites pass every 5 days or so at mid latitudes, but cloudy days give no data.
- The cloud mask misses some thin cloud and haze edges; a composite over several dates helps.
- Sentinel-2 flies since mid 2015; a recent scene appears in the catalog some hours or days
  after the pass.

## References

- [Sentinel-2 (Copernicus)](https://sentiwiki.copernicus.eu/web/s2-mission)
- [Earth Search STAC API](https://earth-search.aws.element84.com/v1)
- Free and open Copernicus data; no key or account needed.
