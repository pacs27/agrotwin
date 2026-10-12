# PNOA-LiDAR

`pnoa/lidar` · sources · PNOA LiDAR

How tall the vegetation or the buildings are, or how high the surface is, from Spain's national
airborne LiDAR.

## What it does

Asks the IGN's web coverage service for a raster it derives from the PNOA-LiDAR point clouds,
for each tile of work a little wider than the tile, and warps it onto the field's grid. The
service works in ETRS89 / UTM 30N for all of Spain; the field may use any CRS.

The products are normalized surface models (the height of one class of points above the ground)
or the surface model itself (the height of whatever is on top above sea level). Heights come in
whole metres. The layer has no time: it applies at every time.

## When to use it

- Finding and counting trees, measuring their height, or mapping where the canopy is: Local
  maxima on `vegetation_height` gives one peak per tree.
- Canopy volume or gaps in an orchard, hedges and windbreaks.
- For the bare ground's relief at 30 m anywhere, the Copernicus DEM; for vigour, a satellite.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **product** (default `vegetation_height`): `vegetation_height`, trees and bushes above the
  ground in metres (0 where there are none), at 2.5 m; `building_height`, the same for buildings;
  `surface`, the height above sea level of the ground, trees or roofs on top, at 5 m.
- **resolution** (default `2.5m`): the pixel size. Finer than the product's own only
  interpolates.
- **crs**, **bbox**: the grid, when there is no field shape.

## Output

A layer of heights in metres (`m`), with no time.

## Example

Tree tops over a plot, counted:

```yaml
- id: height
  op: pnoa/lidar@1
  inputs: [plot]
  params: { product: vegetation_height }
- id: tops
  op: core/peaks@1
  inputs: [height]
  params: { radius: 2, min: 2 }
- id: count
  op: core/zonal_stats@1
  inputs: [tops, plot]
  params: { stat: sum }
```

## Limits

- Mainland Spain and the Balearic Islands; a field elsewhere is an error that says so.
- The heights are those of the flight, which may be several years old: young plantations, felled
  or pruned trees are not up to date.
- Whole metres and 2.5 m pixels: small trees and shrubs below about 1 to 2 m are hard to tell
  from the ground, and touching crowns may merge.

## References

- [PNOA-LiDAR (IGN)](https://pnoa.ign.es)
- Data from the Instituto Geográfico Nacional of Spain, free (CC BY 4.0, credit the IGN); no key
  or account needed.
