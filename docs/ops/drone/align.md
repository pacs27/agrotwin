# Align photos

`drone/align` · drone · COLMAP

Works out where each photograph was taken from and how its camera sees (structure from motion).

## What it does

1. Finds SIFT features in each photograph of the band to align (`band`).
2. Matches each photograph with its neighbours by GPS position.
3. Solves every camera's position, orientation and lens distortion with COLMAP's incremental
   mapper, the GPS positions as priors (a camera calibrated by its maker keeps its focal length:
   over a flat field it cannot be told from the height).
4. Places the result on the map by the similarity that best fits the cameras to their GPS
   positions.
5. Lines up each other band of the same camera head with the aligned one: a homography found by
   maximising the correlation of their edges (ECC on gradient magnitude, coarse to fine), started
   from DJI's calibration when the photographs carry it.

It runs when a map first needs it and is kept in the cache folder (`~/.cache/agrotwin/drone`).
COLMAP runs through its Python package, pycolmap, for agrotwin's Python
(`uv pip install pycolmap`).

## When to use it

- Before drone/surface@1 and drone/orthophoto@1: they read the aligned cameras.
- Align on the band with the most texture over the field: green by default; `nir` over dense
  canopy.

## Settings

- **band** (the band with the most photographs): the band to align.
- **features** (default `8192`): SIFT features per photograph, at most; more aligns uniform crops
  better, slower.

## Output

The same photographs, marked to be aligned.

## Example

```yaml
- { id: aligned, op: drone/align@1, inputs: [reflectance], params: { band: green } }
```

## Limits

- Needs overlap: 75% forward and 70% to the side, as mapping flight plans set.
- Very uniform fields (a closed crop at a low height) may not align.
- The RGB camera is aligned on its own (another drone/images@1).

## References

- [COLMAP](https://colmap.github.io/) (BSD-3-Clause)
- Evangelidis, G. D. and Psarakis, E. Z. (2008). Parametric image alignment using enhanced
  correlation coefficient maximization. IEEE TPAMI 30(10).
