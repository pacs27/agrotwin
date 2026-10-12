# Orthophoto

`drone/orthophoto` · drone · your own flight

One band of the aligned photographs as a map.

## What it does

For each pixel of a grid in the flight's UTM zone:

1. Its height: from the connected height model (drone/surface@1, a DEM, PNOA LiDAR), shifted to
   the GPS's heights by the median difference with the alignment's points; with none, the flight's
   mean ground.
2. The capture whose camera was most straight above it (nearest centre) and saw it.
3. Where the point falls on that capture's photograph of `band` (the camera's lens model, and for
   another band than the aligned one, the homography that lines them up), read bilinearly.
4. As reflectance, when drone/reflectance@1 came before.

## When to use it

- Any map from a drone flight: one node per band, then core/spectral_index@1 or core/expr@1 for
  indices, core/aggregate@1 for statistics per plot.

## Inputs

- **photos**: the aligned photographs (drone/align@1).
- **elevation** (optional): the height of the ground or the surface, in metres.

## Settings

- **band**: `blue`, `green`, `red`, `red_edge`, `nir`, `gray`, or the RGB camera's `rgb_red`,
  `rgb_green`, `rgb_blue`.
- **resolution** (the photographs' ground pixel, rounded up): the pixel size.

## Output

The band's values (levels, or reflectance times one factor shared by every band); pixels no
photograph saw are empty.

## Example

```yaml
- { id: nir, op: drone/orthophoto@1, inputs: [aligned, surface], params: { band: nir, resolution: 5cm } }
- { id: red, op: drone/orthophoto@1, inputs: [aligned, surface], params: { band: red, resolution: 5cm } }
- { id: ndvi, op: core/spectral_index@1, inputs: [nir, red], params: { index: ndvi } }
```

## Limits

- Not a true orthophoto: what is hidden behind a tall tree in the photograph chosen is not taken
  from another one.
- Seams between photographs are not blended; with reflectance and the sunlight sensor they are
  faint.
