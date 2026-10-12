# Python

`code/python` · functions · Python

Your own Python over the inputs, written in the twin and run sealed off from the computer.

## What it does

The code is the body of a function. Its arguments are the inputs, each named by its node id, and
`grid`:

- a layer on a grid is a 2-D numpy array, rows from the north, NaN for nodata; `grid` has `crs`,
  `transform`, `resolution`, `width` and `height`;
- a points layer (sensors, samples) is a 1-D array of its values, and `grid.xy` their places
  (N x 2, in `grid.crs`);
- a shape (a plot, a zone) is an object with `geojson` (WGS 84) and `mask` (True inside, over the
  grid; None for points).

`np`, `math` and `ndimage` (scipy's) are ready, and those are all it may import. It runs once over
the whole grid (or every point) and returns one value per pixel (or point), or one number for
all. `print(...)` lines are kept for the run's report.

The code lives in the twin, so a twin with code can be shared, because it only ever runs in the
operating system's sandbox: `sandbox-exec` on macOS, `bwrap` (bubblewrap) on Linux. Inside it
there is no network, no file written, no home folder or environment variable read and no program
started. On any other system, or without that tool, the step is refused, never run unsandboxed.
The code is checked when the step is added (imports, forbidden names, a `return`), and errors
point at the line.

## When to use it

- A calculation no existing step does: a statistic over a plot, a neighbourhood filter, a rule
  with several branches.
- For a plain formula on layers, a Raster calculator is simpler and needs no Python.
- When the same function is used in many twins, write it once in your functions folder instead.

## Inputs

- **input**: one or more layers, points or shapes, each reachable in the code by its node id.

## Settings

- **code** (required): the body of the function, ending with `return <array>`; at most 64 KB.
- **units**: the result's units (UCUM); the first input's when left out.

## Output

A layer on the same grid (or points) as the inputs, in `units`.

## Example

Each pixel's vigour as a percentage of the plot's median:

```yaml
- id: relative
  op: code/python@1
  inputs: [september, plot]
  params:
    units: "%"
    code: |
      median = np.nanmedian(september[plot.mask])
      return np.where(plot.mask, 100 * september / median, np.nan)
```

## Limits

- Only numpy, math and scipy.ndimage; no files, network or other libraries.
- Python runs as `AGROTWIN_PYTHON` (the binding's own interpreter) or `python3`, which must have
  numpy; scipy only when installed there.
- One run may take at most 120 seconds.
- An input named like a Python word or a name the code already has (`grid`, `np`, `math`,
  `ndimage`, `print`) is refused: rename its node. An output such as `s2.nir` is `s2_nir` in the
  code.

## References

- [NumPy](https://numpy.org/doc/stable/)
- [scipy.ndimage](https://docs.scipy.org/doc/scipy/reference/ndimage.html)
