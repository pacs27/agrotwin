# Group

`core/group` · groups · a step made of steps

Several steps kept together as one, written inside the twin.

## What it does

A group holds its own steps under `steps:`, with the names of its inputs, the step whose result
it gives, and optionally settings it passes down to its steps. When the twin is added, the group
is replaced by its steps: each runs as an ordinary step under `<group>__<step>`, and the result
takes the group's id, so other steps read the group like any other.

- **inputs**: the group's ports, in order. The group's own `inputs:` connect to them one by one,
  and the steps inside read each port by its name, as if it were a step.
- **output**: the step whose result the group gives.
- **params**: settings of the group, each one setting a param of one or more of its steps
  (`set: step.param`, or a list of them taking the same value).
- **title**, **summary**, **help**: the group's name and description in the editor; without a
  title, the group's id in words.

The steps are checked as a twin's nodes are: unique ids, inputs that are ports or other steps, no
cycle. What they compute is checked against what is connected when the group is added.

## When to use it

- Tidying a long twin: the steps that build one intermediate result (the ground under a machine,
  the depth per sector) folded into one box that can be opened again.
- Selecting nodes and pressing Group in the editor does it, as long as they lead to one result;
  the group can be entered, changed and left, or split back into its steps.
- To reuse the same steps across twins, a flow in its own file fits better.

## Inputs

- As many as the group's `steps.inputs` lists, in that order: layers or shapes, whatever its
  steps read.

## Settings

- Only those listed in `steps.params`, each with the values of the param it sets.

## Output

The result of the step named in `steps.output`: a layer, a shape or a per-zone result.

## Example

The ground under a field and its main line, with 30 m around both, as one step:

```yaml
- id: elevation
  op: core/group@1
  inputs: [field, main_line]
  steps:
    title: Ground
    inputs: [field, main_line]
    output: elevation
    nodes:
      - { id: around_field, op: core/buffer@1, inputs: [field], params: { distance: 30m } }
      - { id: around_main, op: core/buffer@1, inputs: [main_line], params: { distance: 30m } }
      - { id: ground, op: core/union@1, inputs: [around_field, around_main] }
      - { id: elevation, op: copernicus/dem@2, inputs: [ground] }
```

## Limits

- A group gives one result; steps whose results are read from outside it stay outside.
- Settings (date, number, choice) stay outside groups; their steps read them with `{from: id}`.
- Steps inside read only the group's inputs and each other, never other nodes of the twin.
