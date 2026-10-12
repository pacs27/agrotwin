# Surface model

`drone/surface` · drone · COLMAP

The height of the surface (ground, crops, trees) from the points the aligned photographs saw.

## What it does

Puts each point the alignment saw in several photographs in its pixel and keeps the median height
of each pixel; pixels with none take the mean of their neighbours from coarser levels (push-pull),
and a 5x5 median takes off the odd wrong point.

## When to use it

- As the height drone/orthophoto@1 puts each pixel at.
- The crop's or the trees' height: this surface less a terrain model (PNOA LiDAR, Elevation) in
  core/expr@1.

## Inputs

- **photos**: the aligned photographs (drone/align@1).

## Settings

- **resolution** (default `1m`): the pixel; about ten times the photographs' ground pixel is as
  fine as the points allow.

## Output

The surface's height in metres, in the heights the drone's GPS measures (above the ellipsoid or
the sea, as the drone writes them).

## Example

```yaml
- { id: surface, op: drone/surface@1, inputs: [aligned], params: { resolution: 1m } }
```

## Limits

- Made from the sparse points of the alignment, not a dense reconstruction: tree crowns are
  rounded and thin things (wires, posts) are missing.
