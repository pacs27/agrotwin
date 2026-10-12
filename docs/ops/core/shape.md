# Polygons

`core/shape` · vector · Create layer from extent / draw polygon

An area, a field or a part of it, given as polygons with no values.

## What it does

Holds a GeoJSON `Polygon` or `MultiPolygon` in WGS 84 (`[longitude, latitude]` pairs), drawn on
the map or loaded from a file. The geometry is read when the step is added and travels in its
spec, so the map shows it and the steps that read it know their extent before anything is
downloaded or computed.

A shape has no values: it says *where*. Connected to a source (a satellite, a weather service, a
terrain model) it is the area to fetch; connected to Zonal statistics it is one zone; connected
to a mask it is what to keep.

## When to use it

- The field, plot or block a twin is about: the first step of almost every twin.
- Parts of a field drawn by hand: a soil unit, a block of one variety, an area to leave out.
- For places or lines (a probe, a pipe) use Points or Lines; to grow or shrink an area, Buffer.

## Settings

- **geometry** (required): the polygons, `{ type: Polygon, coordinates: [[[lon, lat], ...]] }`
  or a `MultiPolygon`. Each ring is closed (its last point repeats the first); a polygon may have
  holes as further rings.

## Output

A shape: polygons in WGS 84, without values or units.

## Example

A field, and the Sentinel-2 bands over it:

```yaml
- id: field
  op: core/shape@1
  params:
    geometry: { type: Polygon, coordinates: [[[2.07, 46.93], [2.13, 46.93], [2.13, 46.97], [2.07, 46.97], [2.07, 46.93]]] }
- id: s2
  op: sentinel2/l2a@2
  inputs: [field]
  params: { start: "2025-04-01", end: "2025-04-12", cloud_max: 60 }
```

## Limits

- Only areas: points and lines are refused here (Points and Lines take them).
- Coordinates are always longitude then latitude in WGS 84; a file in another CRS must be
  reprojected when loaded.
