// The Chart tab: the values through time of the step selected (or of the one on the map), one
// line per zone of a summary, or a map's mean with its 10th–90th percentile band. Drawn as a
// line, bars or an area: bars by default for what adds up over time (rain, irrigation). Clicking
// or dragging on it chooses the day, which the map then shows too.

import { Box, Group, SegmentedControl, Text, Tooltip } from "@mantine/core";
import { IconChartArea, IconChartBar, IconChartLine } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { unitsWords } from "../explain";
import { valueText } from "../raster";
import { indexAt, months, nearest, paths, span, ticks, xAt, type Kind, type Series } from "../series";
import { charted, chartKindOf, setChartKind, setTime, type State } from "../store";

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
  return <Plot id={id} series={series} units={words} at={state.at} kind={chartKindOf(id)} />;
}

const KIND_WORDS: { value: Kind; label: string; icon: typeof IconChartLine }[] = [
  { value: "line", label: "Line: a state through time (soil water, NDVI)", icon: IconChartLine },
  { value: "bars", label: "Bars: an amount each day (rain, irrigation)", icon: IconChartBar },
  { value: "area", label: "Area: a quantity piling up (water so far)", icon: IconChartArea },
];

function Plot({ id, series, units, at, kind }: { id: string; series: Series; units: string; at?: string; kind: Kind }) {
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
  const [lo0, hi0] = span(series, kind) ?? [0, 1];
  const ys = ticks(Math.min(lo0, 0 <= lo0 && lo0 < hi0 / 3 ? 0 : lo0), hi0);
  const lo = Math.min(lo0, ys[0] ?? lo0);
  const hi = Math.max(hi0, ys[ys.length - 1] ?? hi0);
  const w = Math.max(10, size.w - PAD.left - PAD.right);
  const h = Math.max(10, size.h - PAD.top - PAD.bottom);
  const x = (i: number) => PAD.left + xAt(kind, i, n, w);
  const y = (v: number) => PAD.top + (hi > lo ? h - ((v - lo) * h) / (hi - lo) : h / 2);
  const drawn = paths(series, w, h, kind, [lo, hi]);
  const band = series.band
    ? `M${series.band.hi.map((v, i) => `${x(i).toFixed(1)},${y(Number.isFinite(v) ? v : lo).toFixed(1)}`).join("L")}` +
      `L${series.band.lo.map((v, i) => [i, v] as const).reverse().map(([i, v]) => `${x(i).toFixed(1)},${y(Number.isFinite(v) ? v : lo).toFixed(1)}`).join("L")}Z`
    : "";

  const chosen = nearest(series.times, at);
  const shown = hover ?? chosen ?? n - 1;
  const indexOf = (e: React.PointerEvent) => indexAt(kind, e.clientX - box.current!.getBoundingClientRect().left - PAD.left, n, w);
  const pick = (e: React.PointerEvent) => setTime(series.times[indexOf(e)]);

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
        <Group gap="xs" wrap="nowrap">
          <Text size="xs" c="dimmed" style={{ whiteSpace: "nowrap" }}>
            {hover === undefined ? "Click or drag to choose the day" : "Click to choose this day"}
          </Text>
          <SegmentedControl
            size="xs"
            value={kind}
            onChange={(v) => setChartKind(id, v as Kind)}
            data={KIND_WORDS.map((k) => ({
              value: k.value,
              label: (
                <Tooltip label={k.label} withArrow openDelay={300}>
                  <k.icon size={14} aria-label={k.label} style={{ display: "block" }} />
                </Tooltip>
              ),
            }))}
          />
        </Group>
      </Group>
      <svg
        ref={box}
        className="chart"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          pick(e);
        }}
        onPointerMove={(e) => {
          setHover(indexOf(e));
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
        {kind === "bars" && <rect className="slot" x={PAD.left + (shown * w) / n} y={PAD.top} width={w / n} height={h} />}
        <g transform={`translate(${PAD.left},${PAD.top})`}>
          {series.lines.map((l, i) => (
            <path
              key={l.name}
              className={`series ${kind}`}
              d={drawn[i]}
              style={{ stroke: `var(--spark-${i % 6})`, ...(kind === "line" ? {} : { fill: `var(--spark-${i % 6})` }) }}
            />
          ))}
        </g>
        <line className="cursor" x1={x(shown)} x2={x(shown)} y1={PAD.top} y2={PAD.top + h} />
        {kind !== "bars" &&
          series.lines.map((l, i) =>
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
