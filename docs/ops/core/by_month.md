# Monthly values

`core/by_month` · raster · calendar

A value for each month of the year, at each step of a layer, by the step's month.

## What it does

`values` holds twelve numbers, January first. At each time step of the input, every pixel takes
the number of that step's month (in UTC), in `units`; a pixel with no data in the input has none
in the result. The input's values are not read: it gives only the steps, the grid and where there
is data.

## When to use it

- A curve that changes through the year and repeats every year: a crop coefficient by month, the
  share of the water need a deficit strategy gives each month, a monthly price.
- Lining that curve up with a daily series, so a Raster calculator can multiply them step by step.
- A single number for every step is a Constant; ranges of a value into classes is Reclassify by
  table.

## Inputs

- **steps**: a layer with times; its steps and grid are the ones the result has.

## Settings

- **values**: twelve numbers, January first.
- **units** (default `1`): the UCUM units of the values (`1`, `mm`, `kg/ha`).

## Output

A layer on the input's grid and steps, in `units`: at each step, its month's value.

## Example

A crop coefficient by month on the days of the reference evapotranspiration:

```yaml
- id: kc
  op: core/by_month@1
  inputs: [et0]
  params: { values: [0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, 0.65], units: "1" }
```

## Limits

- One value per month: a change in the middle of a month is not seen, and the value jumps on the
  1st.
- The months are calendar months in UTC, the same every year and in both hemispheres; for a crop
  whose stages move with the sowing date, the values must be written for that season.
