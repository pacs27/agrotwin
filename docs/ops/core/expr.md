# Raster calculator

`core/expr` · raster · Raster calculator

A formula over its inputs, each named by its node id; the units are checked.

## What it does

For every pixel, the formula in `expr` is worked out with the values of the connected layers. A
name in the formula is the id of an input (`ndvi`, or `crop.evaporation` for one output of a node
with several). The inputs are brought to the same grid and the same times first, and a pixel with
no data in an input it reads has no data in the result.

The formula takes numbers, `+ - * /`, `^` with a whole number (`x ^ 2`), parentheses, comparisons
(`<`, `<=`, `>`, `>=`, `==`, `!=`), which give 1 or 0 without units, and the functions `abs`,
`sqrt`, `exp`, `ln`, `min(a, b)`, `max(a, b)` and `where(condition, a, b)`.

The units of the result follow from the formula: adding `mm` to `mm` gives `mm`, `mm` times `1`
gives `mm`. A formula that adds quantities that do not fit (`mm` and `K`) is refused before
anything is downloaded, and the message says which input to convert.

## When to use it

- A rule or index written once in plain arithmetic: `1.44 * ndvi - 0.1`, `height >= tree_height`.
- A 1/0 condition for a mask, a count or an alarm: `ndvi > 0.3`.
- For a single product or sum, Multiply or Add say the same in one step; for ranges into classes,
  Reclassify by table is shorter.

## Inputs

- **layer**: one or more layers or constants, any units. Each is named in the formula by its id.

## Settings

- **expr**: the formula. Every name in it must be one of the connected inputs.

## Output

A layer on the inputs' common grid and times, in the units the formula gives (no units for a
comparison).

## Example

Ground cover from NDVI with a linear calibration, its two numbers as constants:

```yaml
- { id: slope, op: core/const@1, params: { value: 126, units: "%" } }
- { id: offset, op: core/const@1, params: { value: 18, units: "%" } }
- id: cover_from_ndvi
  op: core/expr@1
  inputs: [ndvi, slope, offset]
  params: { expr: "slope * ndvi - offset" }
```

## Limits

- Numbers written in the formula have no units: give a quantity with units as a Constant step and
  name it, so the units are checked.
- `^` takes only a whole number written in the formula, not a layer.
- It works pixel by pixel: no neighbours (Focal statistics) and no other times (Statistics per
  period).
