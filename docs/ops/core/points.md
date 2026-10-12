# Points

`core/points` · vector · Create layer / add point features

Places with no values, drawn on the map or loaded from a file.

## What it does

Holds a GeoJSON `Point` or `MultiPoint` in WGS 84 (`[longitude, latitude]`). Like Polygons, the
geometry travels in the step's spec, so the map draws it and the steps that read it know where it
is before anything runs.

## When to use it

- A place that matters on its own: a soil probe, a trap, a well, a pump, a hydrant, where a
  sample was taken.
- Reading a map at those places (Sample raster values), or feeding steps that need a location,
  such as the inlet of a pipe network.
- To make an area around them (a disc of 20 m around a probe), follow with Buffer.

## Settings

- **geometry** (required): the points, `{ type: Point, coordinates: [lon, lat] }`, or a
  `MultiPoint` with a list of them.

## Output

A shape made of points in WGS 84, without values or units.

## Example

A hydrant and the main line that leaves it:

```yaml
- id: hydrant
  op: core/points@1
  params:
    geometry: { type: Point, coordinates: [-4.8572, 37.8362] }
- id: main_line
  op: core/lines@1
  params:
    geometry: { type: LineString, coordinates: [[-4.8572, 37.8362], [-4.857, 37.8355]] }
```

## Limits

- Points carry no readings: values measured at them come from a live input or a file, not from
  this step.
- Points have no inside: steps that read an area refuse them until they are buffered.
