# Copernicus DEM GLO-30

`copernicus/dem` · sources · Copernicus DEM

How high the ground is, in metres above sea level, at 30 m anywhere on Earth.

## What it does

Reads the Copernicus DEM GLO-30, a digital surface model of the whole Earth, from its 1° tiles,
found through the Earth Search STAC API and stored as public files on AWS open data. A field
across a tile edge reads every tile under it, joined before resampling, so there is no seam.
Heights are metres above the EGM2008 geoid (about mean sea level).

The model has no time: it is one layer that applies at every time, so it combines with daily
weather or satellite scenes of any date. It does not change, so its reads are cached.

### Versions

- `@1` gives the elevation, the slope or the aspect, chosen with `product`.
- `@2` gives only the elevation; slope and aspect are the Slope and Aspect steps over it.

## When to use it

- The relief of a farm: elevation, and through other steps slope, aspect, hollows where cold air
  pools, flow paths and runoff.
- For plot-level detail (terraces, rows, small drains), 30 m is coarse: a national LiDAR model
  (in Spain, PNOA-LiDAR) is finer.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`. Buffer the field first when a later step looks at the slopes around it.

## Settings

- **resolution** (default `30m`): the pixel size. A coarser grid averages; a finer one only
  interpolates, it adds no detail.
- **crs**, **bbox**: the grid, when there is no field shape.

## Output

A layer of elevation in metres (`m`), with no time.

## Example

The low spots of an area: where the ground is below the mean of its surroundings.

```yaml
- { id: around, op: core/buffer@1, inputs: [field], params: { distance: 600m } }
- id: elevation
  op: copernicus/dem@2
  inputs: [around]
- id: surroundings
  op: core/focal@1
  inputs: [elevation]
  params: { stat: mean, radius: 10 }
```

## Limits

- It is a surface model: over forests and towns it gives the top of the trees or roofs, not the
  ground.
- Vertical error of a few metres; small differences between neighbouring pixels are not reliable.

## References

- Copernicus DEM GLO-30, by ESA for the Copernicus programme (from the TanDEM-X mission).
- [Earth Search STAC API](https://earth-search.aws.element84.com/v1), collection `cop-dem-glo-30`
- Free to use; no key or account needed.
