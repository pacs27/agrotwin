# Number

`core/number` · sources · settings

A number set once and wired into the settings of other steps (`{from: <id>}`).

## What it does

It holds one number, `value`. Any setting of any other step can be written as `{from: <id>}`
instead of a value, and then reads this number. Before a step is checked the engine puts the
number in place of the wire, so the step checks it as if it had been written there: a number out
of the range a setting takes is that step's error, and the message says where it came from.

It computes nothing and is not a layer: it does not enter a formula as an input, and it leaves no
result of its own.

## When to use it

- A threshold or a target that several steps share, or that a user changes often: change it here
  and every step wired to it follows.
- A number that enters a formula as a layer, with units, is a Constant instead.

## Inputs

None.

## Settings

- **value**: the number.

## Output

No layer: its number, in the settings wired to it.

## Example

The soil water level that starts irrigation, set once and read by a crop model:

```yaml
- { id: refill_below, op: core/number@1, params: { value: 60 } }
- id: max_canopy
  op: aquacrop/fit_canopy@1
  inputs: [weather.tmin, weather.tmax, weather.rain, weather.et0, seen_peak, soil]
  params: { crop: { from: crop }, irrigation: { from: method }, threshold: { from: refill_below } }
```

## Limits

- The number has no units of its own: it is read in the units the wired setting expects.
- A wire is written `{from: <id>}` and nothing else in that object.
