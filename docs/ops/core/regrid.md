# Align rasters

`core/regrid` · raster · Align rasters / Resample

The layer on another grid of the same CRS: a template's, or the one `resolution` and `bbox` give.

## What it does

The layer is moved to a new grid in its own CRS. With a second input (a template) the new grid is
the template's, so both line up pixel for pixel. Without one, it is the layer's own grid with the
pixel size changed by `resolution`, the extent changed by `bbox`, or both.

`method` says how each new pixel is filled: `nearest` takes the closest old pixel, `bilinear`
blends the four around it, and `mean`, `sum`, `min` and `max` combine the old pixels a larger new
pixel covers. When it is not given, the catalog's rule for the variable is used (its
`upsample.space` towards smaller pixels, its `cell_methods.area` towards larger ones); a layer the
catalog says nothing of needs `method`. Units, variable and times stay the input's.

## When to use it

- Matching a layer to another before comparing them pixel by pixel, at the other's resolution.
- Coarser or finer pixels: a 30 m elevation on a 10 m grid, a 1 m result summed into 10 m cells.
- A change of CRS is Reproject, which changes the CRS and the grid at once.

## Inputs

- **layer**: a layer on a grid, any units.
- **template** (optional): a layer whose grid (CRS, pixel size and extent) is the one to go to.

## Settings

- **resolution**: the new pixel size with its unit, in the unit of the CRS (`10m`, `0.0001deg`).
  Not with a template.
- **bbox**: the new extent `[xmin, ymin, xmax, ymax]` in the units of the CRS. Not with a
  template.
- **method**: `nearest`, `bilinear`, `mean`, `sum`, `min` or `max`; by default the catalog's for
  the variable.

## Output

The layer on the new grid, in its own units.

## Example

A 30 m elevation on a 10 m grid, blended between pixels:

```yaml
- { id: elevation, op: copernicus/dem@2, inputs: [area] }
- id: ground
  op: core/regrid@1
  inputs: [elevation]
  params: { resolution: 10m, method: bilinear }
```

## Limits

- The template must be in the same CRS as the layer, and `resolution` in the same unit as the
  layer's pixel size.
- Finer pixels add no detail: `bilinear` only smooths between the old values.
- `nearest` is the one for classes and labels; blending them gives classes that do not exist.
