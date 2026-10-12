# Constant

`core/const` · sources · Create constant raster layer

A number, the same everywhere and at every time.

## What it does

A layer whose value is `value`, in `units`, at every pixel and every time. With no grid of its
own it takes the grid and the times of whatever it is combined with, so `0.9` times a map is that
map scaled by 0.9. `crs`, `resolution` and `bbox` give it a grid of its own, and `freq` a
frequency, when it must stand alone.

With `variable`, the number is said to be that catalog quantity, and its `units` must fit the
quantity's.

## When to use it

- A price, a crop coefficient, a threshold, a target depth or a pixel area used in a formula.
- Giving a number its units, so the formula it enters is checked (`10 mm`, not `10`).
- A number set once and wired into the settings of other steps (a threshold, a date, a word) is
  a Number, Datetime or Enum step instead.

## Inputs

None.

## Settings

- **value**: the number, in `units`.
- **units** (default `1`): its UCUM units (`kg/ha`, `mm`, `Cel`, `m2`; `1` for no units).
- **variable**: the catalog alias of the quantity, when the number is one.
- **freq**: how often it has a value, as an ISO 8601 duration (`P1D`).
- **crs**, **resolution**, **bbox**: a grid of its own: an EPSG code, a pixel size (`10m`) and
  the extent `[xmin, ymin, xmax, ymax]` in the units of the CRS.

## Output

A layer of one value, in `units`, on the grid of the layers it meets (or its own).

## Example

The height above which a pixel counts as tree crown:

```yaml
- { id: tree_height, op: core/const@1, params: { value: 1.5, units: m } }
- id: canopy
  op: core/expr@1
  inputs: [height, tree_height]
  params: { expr: "height >= tree_height" }
```

## Limits

- The value does not change over space or time; a value per month is Monthly values, a value per
  class is Reclassify by table.
