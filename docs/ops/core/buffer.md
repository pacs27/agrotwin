# Buffer

`core/buffer` · vector · Buffer

The shape grown by a distance in metres, or shrunk with a negative one.

## What it does

The shape is projected to the UTM zone of its centre, grown (or shrunk) there by `distance` with
GEOS, and brought back to WGS 84, so the distance is true metres on the ground wherever the field
is. An invalid polygon (one that crosses itself) is repaired first.

Areas grow or shrink. Points and lines only grow: a point becomes a disc around it, a line a strip
along it.

## When to use it

- The field without its headland or border, where rows end and machines turn: `-10m`.
- The area around a field, a pipe or a pump, to fetch terrain or imagery that covers it: `30m`.
- A strip along a hedge, a ditch or a watercourse, from Lines; a disc around a probe, from Points.

## Inputs

- **shape**: a shape made of areas, lines or points.

## Settings

- **distance** (required): how far to grow, in metres (`10m`); negative shrinks (`-10m`), and only
  for areas. `10`, `10 m` and `10 metres` are read as `10m`; zero is refused.

## Output

A shape (polygons in WGS 84), without values or units.

## Example

The inside of an orchard, 10 m in from its edges, and the ground around it for an elevation
model:

```yaml
- id: inner
  op: core/buffer@1
  inputs: [orchard]
  params: { distance: -10m }
- id: around
  op: core/buffer@1
  inputs: [orchard]
  params: { distance: 60m }
```

## Limits

- A shrink that leaves no area (a narrow field and a large negative distance) is an error.
- Distances are measured in one UTM zone: for a shape hundreds of kilometres wide they drift.
- Corners of a grown shape are rounded, not square.
