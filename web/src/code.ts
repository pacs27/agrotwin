// What a Python node's code can use, as the editor lists and completes it: the node's inputs (by
// the id of the node they come from), `grid`, and the functions of numpy, scipy.ndimage and math
// that the sandbox makes ready (`engine/src/code_worker.py`). Only a list for people to pick from:
// what is allowed is the engine's to say, when the code is checked.

export interface Name {
  /** What is written: `np.where`, `dem`. */
  label: string;
  /** What is inserted, when it is more than the label (`np.where(cond, a, b)`). */
  insert?: string;
  /** One line on what it does. */
  info: string;
}

export interface Library {
  title: string;
  names: Name[];
}

const call = (label: string, args: string, info: string): Name => ({ label, insert: `${label}(${args})`, info });

export const LIBRARIES: Library[] = [
  {
    title: "Pixel by pixel",
    names: [
      call("np.where", "condition, then, otherwise", "Picks, pixel by pixel, one value or another"),
      call("np.clip", "a, low, high", "Keeps values between two limits"),
      call("np.abs", "a", "Absolute value"),
      call("np.sqrt", "a", "Square root"),
      call("np.exp", "a", "e to the power of"),
      call("np.log", "a", "Natural logarithm"),
      call("np.isnan", "a", "True where there is no value"),
      call("np.nan_to_num", "a, nan=0", "Fills the empty pixels with a number"),
      call("np.maximum", "a, b", "The larger of two layers, pixel by pixel"),
      call("np.minimum", "a, b", "The smaller of two layers, pixel by pixel"),
      call("np.round", "a, 2", "Rounds to some decimals"),
      call("np.digitize", "a, [0.2, 0.5, 0.8]", "Classes by thresholds (0, 1, 2…)"),
    ],
  },
  {
    title: "Statistics",
    names: [
      call("np.nanmean", "a", "Mean, leaving out empty pixels"),
      call("np.nanmedian", "a", "Median, leaving out empty pixels"),
      call("np.nanstd", "a", "Standard deviation, leaving out empty pixels"),
      call("np.nanmin", "a", "Smallest value"),
      call("np.nanmax", "a", "Largest value"),
      call("np.nanpercentile", "a, 90", "A percentile (0 to 100)"),
      call("np.nansum", "a", "Sum, leaving out empty pixels"),
      call("np.count_nonzero", "a", "How many pixels are true or not zero"),
    ],
  },
  {
    title: "Neighbourhood (ndimage)",
    names: [
      call("ndimage.uniform_filter", "a, 3, mode=\"nearest\"", "Mean of each pixel's window (3×3…)"),
      call("ndimage.median_filter", "a, 3", "Median of each pixel's window"),
      call("ndimage.gaussian_filter", "a, 1.5", "Gaussian smoothing"),
      call("ndimage.maximum_filter", "a, 3", "Largest value in each window"),
      call("ndimage.minimum_filter", "a, 3", "Smallest value in each window"),
      call("ndimage.sobel", "a, axis=0", "Edges (gradient) along one axis"),
      call("ndimage.label", "mask", "Numbers each connected patch: (labels, count)"),
      call("ndimage.binary_opening", "mask, iterations=1", "Removes specks from a mask"),
      call("ndimage.binary_closing", "mask, iterations=1", "Fills small holes in a mask"),
      call("ndimage.distance_transform_edt", "~mask", "Distance of each pixel to the mask"),
    ],
  },
  {
    title: "Building arrays",
    names: [
      call("np.full_like", "a, 0.0", "A layer like another, all one value"),
      call("np.zeros_like", "a", "A layer like another, all zeros"),
      call("np.stack", "[a, b]", "Stacks layers"),
      { label: "np.nan", info: "No value (an empty pixel)" },
      { label: "np.pi", info: "π" },
    ],
  },
  {
    title: "math",
    names: [
      call("math.exp", "x", "e to the power of a number"),
      call("math.log", "x", "Natural logarithm of a number"),
      call("math.radians", "deg", "Degrees to radians"),
      call("math.cos", "x", "Cosine"),
      call("math.sin", "x", "Sine"),
    ],
  },
];

/** What the code gets for an input: a layer's values, or a shape. */
export function inputNames(inputs: { id: string; shape: boolean }[]): Name[] {
  const out: Name[] = [];
  for (const { id, shape } of inputs) {
    if (shape) {
      out.push({ label: id, info: "A shape: .mask (True inside, on the grid) and .geojson" });
      out.push({ label: `${id}.mask`, info: `True inside ${id}, on the grid` });
      out.push({ label: `${id}.geojson`, info: `${id} as GeoJSON (WGS 84)` });
    } else {
      out.push({ label: id, info: "Its values: a numpy array of the grid (or of the points)" });
    }
  }
  return out;
}

export const GRID: Name[] = [
  { label: "grid.crs", info: "The grid's CRS, e.g. EPSG:32630" },
  { label: "grid.resolution", info: "Pixel size, in the CRS's units (metres)" },
  { label: "grid.transform", info: "The 6 numbers that place the grid" },
  call("print", "value", "Shows a value in the Debug tab"),
];

/** Every name the editor completes, for the inputs given. */
export function completions(inputs: { id: string; shape: boolean }[]): Name[] {
  return [...inputNames(inputs), ...GRID, ...LIBRARIES.flatMap((l) => l.names)];
}

/** A first code for a node whose box is empty: the result is what it returns. */
export function starter(inputs: { id: string; shape: boolean }[]): string {
  const layer = inputs.find((i) => !i.shape)?.id;
  const shape = inputs.find((i) => i.shape)?.id;
  if (layer && shape) return `# Only inside ${shape}\nreturn np.where(${shape}.mask, ${layer}, np.nan)\n`;
  if (layer) return `# The result is what you return: an array like ${layer}\nreturn ${layer} * 1.0\n`;
  return "# Connect a layer or a shape, then use it by its name\nreturn 0\n";
}
