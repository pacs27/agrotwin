# Lines

`core/lines` · vector · Create layer / add line features

Lines with no values, drawn on the map or loaded from a file.

## What it does

Holds a GeoJSON `LineString` or `MultiLineString` in WGS 84 (`[longitude, latitude]` pairs). Like
Polygons, the geometry travels in the step's spec, so the map draws it and the steps that read it
know where it is before anything runs.

## When to use it

- Anything long and narrow on the ground: a hedge, a ditch, a track, a pipe, a row.
- As the input of steps that read lines, such as a pipe network's mains and laterals.
- To turn lines into an area (a strip along a hedge, a setback from a ditch), follow with Buffer.

## Settings

- **geometry** (required): the lines, `{ type: LineString, coordinates: [[lon, lat], ...] }`, or a
  `MultiLineString` with one list of points per line.

## Output

A shape made of lines in WGS 84, without values or units.

## Example

A main line from a pump, and 30 m around it to fetch the terrain under it:

```yaml
- id: main_line
  op: core/lines@1
  params:
    geometry: { type: LineString, coordinates: [[-1.7305, 39.0733], [-1.73383, 39.07248]] }
- id: around_main
  op: core/buffer@1
  inputs: [main_line]
  params: { distance: 30m }
```

## Limits

- Lines have no inside: most steps that read an area refuse them until they are buffered.
- Coordinates are longitude then latitude in WGS 84.
