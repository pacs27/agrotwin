# Multiply

`core/mul` · raster · Raster calculator (a * b)

The product of two layers, spot by spot; their units multiply.

## What it does

For every pixel, the value of `a` times the value of `b`. The two layers are brought to the same
grid and the same times first, so they may come from different sources. A pixel with no data in
either layer has no data in the result.

The units of the result are the product of the inputs' units: a crop coefficient (`1`) times a
reference evapotranspiration (`mm/d`) gives `mm/d`.

## When to use it

- Scaling one layer by another: a coefficient, a mask of 0 and 1, a fraction.
- For a longer formula, a Raster calculator step says it in one expression.

## Inputs

- **a**: a layer, any units.
- **b**: a layer, any units.

## Output

A layer on the inputs' common grid, in the units of `a` times the units of `b`.

## Example

Crop evapotranspiration from a crop coefficient and the reference evapotranspiration:

```yaml
- id: etc
  op: core/mul@1
  inputs: [kc, et0]
```

## Limits

- Both inputs must cover the same place; outside their overlap there is no data.
