// A small drawing of an example twin that uses a step: its steps as boxes, left to right in the
// order data flows, the step being read in colour. Clicking it opens the example.

import { Text, Tooltip, UnstyledButton } from "@mantine/core";
import type { OpExample } from "../api";
import { layout } from "../sketch";
import { openExample } from "../store";

const W = 112;
const H = 24;
const GAP_X = 36;
const GAP_Y = 10;

export function ExampleSketch({ example, op }: { example: OpExample; op: string }) {
  const at = layout(example);
  const cols = Math.max(...[...at.values()].map((p) => p.col)) + 1;
  const rows = Math.max(...[...at.values()].map((p) => p.row)) + 1;
  const x = (id: string) => (at.get(id)?.col ?? 0) * (W + GAP_X) + 4;
  const y = (id: string) => (at.get(id)?.row ?? 0) * (H + GAP_Y) + 4;
  const width = cols * (W + GAP_X) - GAP_X + 8;
  const height = rows * (H + GAP_Y) - GAP_Y + 8;
  const name = example.name.replace(/\.twin\.yaml$/, "");

  return (
    <Tooltip label="Open this example as a new twin" openDelay={300}>
      <UnstyledButton className="docs-example" onClick={() => void openExample(example.name)}>
        <svg viewBox={`0 0 ${width} ${height}`} width={width} style={{ maxWidth: "100%", height: "auto" }} role="img" aria-label={`Example ${name}`}>
          {example.wires.map(([from, to], i) => {
            const x1 = x(from) + W;
            const y1 = y(from) + H / 2;
            const x2 = x(to);
            const y2 = y(to) + H / 2;
            const mid = (x1 + x2) / 2;
            return <path key={i} d={`M${x1},${y1} C${mid},${y1} ${mid},${y2} ${x2},${y2}`} className="docs-example-wire" />;
          })}
          {example.nodes.map((n) => (
            <g key={n.id} transform={`translate(${x(n.id)},${y(n.id)})`} className={n.op.split("@")[0] === op ? "docs-example-this" : undefined}>
              <title>{n.op}</title>
              <rect width={W} height={H} rx={5} className="docs-example-box" />
              <text x={W / 2} y={H / 2 + 4} textAnchor="middle" className="docs-example-label">
                {n.id.length > 16 ? `${n.id.slice(0, 15)}…` : n.id}
              </text>
            </g>
          ))}
        </svg>
        <Text size="xs" c="dimmed" mt={4} lineClamp={2}>
          <b>{name}</b> · {example.about}
        </Text>
      </UnstyledButton>
    </Tooltip>
  );
}
