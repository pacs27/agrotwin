// The Chart tab: the values through time of the step selected (or of the one on the map), one
// line per zone of a summary, or a map's mean with its 10th–90th percentile band. Clicking or
// dragging on it chooses the day, which the map then shows too.

import { Box, Group, Text } from "@mantine/core";
import { IconChartLine } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { unitsWords } from "../explain";
import { valueText } from "../raster";
import { extent, months, nearest, ticks, type Series } from "../series";
import { charted, setTime, type State } from "../store";

const PAD = { left: 52, right: 16, top: 10, bottom: 24 };

function day(t: string | undefined): string {
  return t ? new Date(t).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }) : "";
}

export function Chart({ state }: { state: State }) {
  const id = charted();
  const series = id ? state.results[id]?.series : undefined;
  if (!id || !series) {
    return (
      <Box className="chart-pane">
        <Group gap="xs" c="dimmed" m="auto">
          <IconChartLine size={18} />
          <Text size="sm">Click a step whose box has a line: its values day by day show here.</Text>
        </Group>
      </Box>
    );
  }
  const units = state.specs[id]?.units;
  const words = units && units !== "1" ? (unitsWords(units) ?? units) : "";
  return <Plot id={id} series={series} units={words} at={state.at} />;
}

function Plot({ id, series, units, at }: { id: string; series: Series; units: string; at?: string }) {
  const box = useRef<SVGSVGElement>(null);
  const [size, setSize] = useState({ w: 600, h: 200 });
  const [hover, setHover] = useState<number>();
  useEffect(() => {
    const el = box.current!;
    const ro = new ResizeObserver(() => setSize({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const n = series.times.length;
  const [lo0, hi0] = extent(series) ?? [0, 1];
  const ys = ticks(Math.min(lo0, 0 <= lo0 && lo0 < hi0 / 3 ? 0 : lo0), hi0);
  const lo = Math.min(lo0, ys[0] ?? lo0);
  const hi = Math.max(hi0, ys[ys.length - 1] ?? hi0);
  const w = Math.max(10, size.w - PAD.left - PAD.right);
  const h = Math.max(10, size.h - PAD.top - PAD.bottom);
  const x = (i: number) => PAD.left + (n > 1 ? (i * w) / (n - 1) : w / 2);
  const y = (v: number) => PAD.top + (hi > lo ? h - ((v - lo) * h) / (hi - lo) : h / 2);
  const line = (values: number[]) => {
    let d = "";
    let pen = false;
    values.forEach((v, i) => {
      if (!Number.isFinite(v)) return void (pen = false);
      d += `${pen ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
      pen = true;
    });
    return d;
  };
  const band = series.band
    ? `M${series.band.hi.map((v, i) => `${x(i).toFixed(1)},${y(Number.isFinite(v) ? v : lo).toFixed(1)}`).join("L")}` +
      `L${series.band.lo.map((v, i) => [i, v] as const).reverse().map(([i, v]) => `${x(i).toFixed(1)},${y(Number.isFinite(v) ? v : lo).toFixed(1)}`).join("L")}Z`
    : "";

  const chosen = nearest(series.times, at);
  const shown = hover ?? chosen ?? n - 1;
  const indexAt = (e: React.PointerEvent) => {
    const r = box.current!.getBoundingClientRect();
    const k = Math.round(((e.clientX - r.left - PAD.left) / w) * (n - 1));
    return Math.min(n - 1, Math.max(0, k));
  };
  const pick = (e: React.PointerEvent) => setTime(series.times[indexAt(e)]);

  return (
    <Box className="chart-pane">
      <Group justify="space-between" gap="xs" wrap="nowrap" mb={4}>
        <Text size="sm" fw={600} truncate>
          {id}
          {units && (
            <Text span c="dimmed" fw={400}>
              {" "}
              · {units}
            </Text>
          )}
          <Text span c="dimmed" fw={400} size="xs">
            {" "}
            · {n} times, {day(series.times[0])} – {day(series.times[n - 1])}
          </Text>
        </Text>
        <Text size="xs" c="dimmed" style={{ whiteSpace: "nowrap" }}>
          {hover === undefined ? "Click or drag to choose the day" : "Click to choose this day"}
        </Text>
      </Group>
      <svg
        ref={box}
        className="chart"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          pick(e);
        }}
        onPointerMove={(e) => {
          setHover(indexAt(e));
          if (e.buttons) pick(e);
        }}
        onPointerLeave={() => setHover(undefined)}
      >
        {ys.map((v) => (
          <g key={v}>
            <line className="grid" x1={PAD.left} x2={PAD.left + w} y1={y(v)} y2={y(v)} />
            <text className="tick" x={PAD.left - 6} y={y(v) + 4} textAnchor="end">
              {valueText(v)}
            </text>
          </g>
        ))}
        {months(series.times).map((m) => (
          <g key={m.index}>
            <line className="axis" x1={x(m.index)} x2={x(m.index)} y1={PAD.top + h} y2={PAD.top + h + 4} />
            <text className="tick" x={x(m.index) + 3} y={PAD.top + h + 16}>
              {m.label}
            </text>
          </g>
        ))}
        <line className="axis" x1={PAD.left} x2={PAD.left + w} y1={PAD.top + h} y2={PAD.top + h} />
        {band && <path className="band" d={band} />}
        {series.lines.map((l, i) => (
          <path key={l.name} className="series" d={line(l.values)} style={{ stroke: `var(--spark-${i % 6})` }} />
        ))}
        <line className="cursor" x1={x(shown)} x2={x(shown)} y1={PAD.top} y2={PAD.top + h} />
        {series.lines.map((l, i) =>
          Number.isFinite(l.values[shown]) ? (
            <circle key={l.name} className="dot" cx={x(shown)} cy={y(l.values[shown])} r={3.5} style={{ fill: `var(--spark-${i % 6})` }} />
          ) : null,
        )}
      </svg>
      <Group gap="md" mt={4} wrap="wrap">
        <Text size="xs" fw={600}>
          {day(series.times[shown])}
        </Text>
        {series.lines.map((l, i) => (
          <Text key={l.name} size="xs" className="chart-key">
            <i style={{ background: `var(--spark-${i % 6})` }} />
            {l.name}: <b>{valueText(l.values[shown])}</b>
            {units && ` ${units}`}
          </Text>
        ))}
        {series.band && (
          <Text size="xs" c="dimmed">
            most of the field: {valueText(series.band.lo[shown])} – {valueText(series.band.hi[shown])}
          </Text>
        )}
      </Group>
    </Box>
  );
}
