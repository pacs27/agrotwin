// The control each param is edited with, chosen by `widgetOf` from what `describe` says of it: a
// list to pick from, a slider between its bounds, a number in metres, a time before the run or a
// date, rows for a table. Whoever does not know a step picks; whoever does can still type.

import { ActionIcon, Box, Button, Group, NumberInput, Select, Slider, Stack, TagsInput, Text } from "@mantine/core";
import { IconPlus, IconX } from "@tabler/icons-react";
import { useEffect, useState } from "react";
import { api, type Param, type UnitChoice, type Variable } from "../api";
import { lengthNumber, show, type Option, type Widget } from "../params";
import { CommitInput } from "./fields";

const OTHER = "\u0000other";

function humanize(name: string): string {
  const words = name.replace(/_/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

interface Props {
  p: Param;
  widget: Widget;
  value: unknown;
  label: React.ReactNode;
  error?: boolean;
  variables: Variable[];
  /** Every unit to pick from (describe's `units.choices`). */
  units?: UnitChoice[];
  /** The units of the layer on the port a `units` widget converts from, when it is known. */
  fromUnits?: string;
  commit: (value: unknown) => void;
}

export function ParamControl(props: Props) {
  const { widget } = props;
  switch (widget.kind) {
    case "choice":
      return <ChoiceControl {...props} options={widget.options} />;
    case "slider":
      return <SliderControl {...props} min={widget.min} max={widget.max} step={widget.step} />;
    case "number":
      return <NumberControl {...props} min={widget.min} max={widget.max} integer={widget.integer} />;
    case "length":
      return <LengthControl {...props} unit={widget.unit} negative={widget.negative} options={widget.options} />;
    case "time":
      return <TimeControl {...props} options={widget.options} />;
    case "units":
      return <UnitsControl {...props} />;
    case "variable":
      return <VariableControl {...props} />;
    case "numbers":
      return <NumbersControl {...props} />;
    case "table":
      return <TableControl {...props} />;
    default:
      return null;
  }
}

/** The default, as the empty choice shows it. */
function fallback(p: Param, words: (v: string) => string): string | undefined {
  return p.default === undefined ? undefined : `${words(show(p.default))} (default)`;
}

/**
 * A list of the accepted words or the usual values; with only examples, `Other…` opens a box for
 * any other value the engine reads.
 */
function ChoiceControl({ p, value, label, error, commit, options }: Props & { options: Option[] }) {
  const closed = !!p.schema?.enum;
  const current = show(value);
  const known = !current || options.some((o) => o.value === current);
  const [typing, setTyping] = useState(!known);
  useEffect(() => setTyping(!known), [known]);
  const wordOf = (v: string) => options.find((o) => o.value === v)?.label ?? v;
  const data = [...options];
  if (!closed) data.push({ value: OTHER, label: "Other…" });
  if (typing) {
    return (
      <Stack gap={2}>
        <CommitInput label={label} error={error} value={current} commit={(t) => commit(t.trim() || undefined)} placeholder={options[0] ? `e.g. ${options[0].value}` : ""} />
        <Button size="compact-xs" variant="subtle" color="gray" w="fit-content" onClick={() => setTyping(false)}>
          Pick from the list
        </Button>
      </Stack>
    );
  }
  // An enum of numbers (`qos: 0 | 1`) sends numbers.
  const back = (v: string) => (closed && typeof p.schema?.enum?.[0] === "number" ? Number(v) : v);
  return (
    <Select
      label={label}
      error={error}
      data={data}
      value={current || null}
      placeholder={fallback(p, wordOf) ?? "Choose…"}
      clearable={!p.required}
      searchable={data.length > 8}
      allowDeselect={false}
      onChange={(v) => {
        if (v === OTHER) setTyping(true);
        else commit(v === null ? undefined : back(v));
      }}
    />
  );
}

/** A number between two bounds, by slider or typed; it is sent when the slider is let go. */
function SliderControl({ p, value, label, error, commit, min, max, step }: Props & { min: number; max: number; step: number }) {
  const given = typeof value === "number" ? value : undefined;
  const shown = given ?? (typeof p.default === "number" ? p.default : min);
  const [draft, setDraft] = useState(shown);
  useEffect(() => setDraft(shown), [shown]);
  return (
    <Box>
      <Group justify="space-between" wrap="nowrap" mb={4}>
        <Text size="sm" fw={500} component="div">
          {label}
        </Text>
        <NumberInput
          size="xs"
          w={84}
          min={min}
          max={max}
          step={step}
          value={draft}
          error={error}
          onChange={(v) => typeof v === "number" && setDraft(v)}
          onBlur={() => draft !== given && commit(draft)}
          onKeyDown={(e) => e.key === "Enter" && draft !== given && commit(draft)}
        />
      </Group>
      <Slider
        min={min}
        max={max}
        step={step}
        value={draft}
        color={given === undefined ? "gray" : undefined}
        label={(v) => String(Math.round(v * 1000) / 1000)}
        onChange={setDraft}
        onChangeEnd={(v) => commit(v)}
        marks={[
          { value: min, label: String(min) },
          { value: max, label: String(max) },
        ]}
        mb="md"
      />
      {given !== undefined && p.default !== undefined && !p.required && (
        <Button size="compact-xs" variant="subtle" color="gray" onClick={() => commit(undefined)}>
          Back to the default ({show(p.default)})
        </Button>
      )}
    </Box>
  );
}

/** A number typed, sent when it is done. */
function NumberControl({ p, value, label, error, commit, min, max, integer }: Props & { min?: number; max?: number; integer: boolean }) {
  const given = typeof value === "number" ? value : typeof value === "string" && value.trim() && !isNaN(Number(value)) ? Number(value) : undefined;
  const [draft, setDraft] = useState<string | number>(given ?? "");
  useEffect(() => setDraft(given ?? ""), [given]);
  const done = () => {
    const v = draft === "" ? undefined : Number(draft);
    if (v !== given) commit(v);
  };
  return (
    <NumberInput
      label={label}
      error={error}
      min={min}
      max={max}
      allowDecimal={!integer}
      placeholder={p.default !== undefined ? `${show(p.default)} (default)` : "A number"}
      value={draft}
      onChange={setDraft}
      onBlur={done}
      onKeyDown={(e) => e.key === "Enter" && done()}
      inputWrapperOrder={["label", "input", "description", "error"]}
    />
  );
}

/** Metres or square metres as a number, with the usual values to pick. */
function LengthControl({ p, value, label, error, commit, unit, negative, options }: Props & { unit: "m" | "m2"; negative: boolean; options: Option[] }) {
  const given = lengthNumber(value);
  const [draft, setDraft] = useState<string | number>(given ?? "");
  useEffect(() => setDraft(given ?? ""), [given]);
  const send = (v: string | number) => {
    const n = v === "" ? undefined : Number(v);
    if (n !== given) commit(n === undefined ? undefined : `${n}${unit}`);
  };
  return (
    <Box>
      <NumberInput
        label={label}
        error={error}
        allowNegative={negative}
        min={negative ? undefined : 0}
        suffix={unit === "m2" ? " m²" : " m"}
        placeholder={p.default !== undefined ? `${show(p.default)} (default)` : options[0] ? `e.g. ${options[0].label}` : ""}
        value={draft}
        onChange={setDraft}
        onBlur={() => send(draft)}
        onKeyDown={(e) => e.key === "Enter" && send(draft)}
        inputWrapperOrder={["label", "input", "description", "error"]}
      />
      {options.length > 0 && (
        <Group gap={4} mt={4}>
          {options.map((o) => (
            <Button key={o.value} size="compact-xs" variant={o.value === show(value) ? "light" : "default"} onClick={() => commit(o.value)}>
              {o.label}
            </Button>
          ))}
        </Group>
      )}
    </Box>
  );
}

const A_DATE = "\u0000date";

/** A time before the run (`30 days before it runs`) from a list, or a date from a calendar. */
function TimeControl({ value, label, error, commit, options }: Props & { options: Option[] }) {
  const current = show(value);
  const relative = !current || options.some((o) => o.value === current) || current.startsWith("now");
  const [dated, setDated] = useState(!relative);
  useEffect(() => setDated(!relative), [relative]);
  const data = [...options];
  if (current.startsWith("now") && !options.some((o) => o.value === current)) data.unshift({ value: current, label: current });
  data.push({ value: A_DATE, label: "A date…" });
  if (dated) {
    return (
      <Stack gap={2}>
        <CommitInput label={label} error={error} type="date" value={current.slice(0, 10)} commit={(t) => commit(t.trim() || undefined)} />
        <Button size="compact-xs" variant="subtle" color="gray" w="fit-content" onClick={() => setDated(false)}>
          Relative to when it runs
        </Button>
      </Stack>
    );
  }
  return (
    <Select
      label={label}
      error={error}
      data={data}
      value={current || null}
      placeholder="Choose…"
      allowDeselect={false}
      onChange={(v) => {
        if (v === A_DATE) setDated(true);
        else if (v) commit(v);
      }}
    />
  );
}

/** A variable of the catalog, by its name in words and its units. */
function VariableControl({ value, label, error, commit, variables }: Props) {
  const data = variables.map((v) => ({ value: v.alias, label: `${humanize(v.alias)} (${v.units === "1" ? "no units" : v.units})` }));
  const current = show(value);
  if (current && !data.some((d) => d.value === current)) data.unshift({ value: current, label: current });
  return (
    <Select
      label={label}
      error={error}
      data={data}
      value={current || null}
      placeholder="Choose what it measures…"
      searchable
      clearable
      onChange={(v) => commit(v ?? undefined)}
    />
  );
}

/** What a group of units measures, by the dimension the engine writes. */
const MEASURES: Record<string, string> = {
  "1": "No units",
  L: "Length, depth",
  L2: "Area",
  L3: "Volume",
  M: "Mass",
  "L-2 M": "Mass per area",
  "L-2": "Count per area",
  "L T-1": "Depth or speed per time",
  "L3 T-1": "Flow",
  "L-1 M T-2": "Pressure",
  "M T-3": "Radiation (power per area)",
  "M T-2": "Energy per area",
  Θ: "Temperature",
  A: "Angle",
  T: "Time",
};

/**
 * Units picked from a list, grouped by what they measure. Converting a layer, only the units it
 * converts to, as the engine says (`x-convertible-from`).
 */
function UnitsControl({ p, value, label, error, commit, units = [], fromUnits, widget }: Props) {
  const from = widget.kind === "units" ? widget.from : undefined;
  const [like, setLike] = useState<UnitChoice[] | undefined>();
  useEffect(() => {
    setLike(undefined);
    if (!from || !fromUnits) return;
    let live = true;
    api.units(fromUnits).then(
      (list) => live && setLike(list),
      () => live && setLike(undefined),
    );
    return () => {
      live = false;
    };
  }, [from, fromUnits]);
  const list = like?.length ? like : units;
  const groups = new Map<string, { value: string; label: string }[]>();
  for (const u of list) {
    const group = MEASURES[u.dimension] ?? "Other";
    groups.set(group, [...(groups.get(group) ?? []), { value: u.code, label: `${u.code} · ${u.title}` }]);
  }
  const current = show(value);
  if (current && !list.some((u) => u.code === current)) groups.set("Written in the twin", [{ value: current, label: current }]);
  const data = [...groups].map(([group, items]) => ({ group, items }));
  return (
    <Select
      label={label}
      error={error}
      data={data}
      value={current || null}
      placeholder={p.default !== undefined ? `${show(p.default)} (default)` : fromUnits && from ? `From ${fromUnits} to…` : "Choose the units…"}
      searchable
      clearable={!p.required}
      allowDeselect={false}
      nothingFoundMessage="No such units"
      onChange={(v) => commit(v ?? undefined)}
    />
  );
}

/** A list of numbers, one tag each: typed and Enter. */
function NumbersControl({ value, label, error, commit }: Props) {
  const list = Array.isArray(value) ? value.map(String) : typeof value === "string" ? value.split(",").map((s) => s.trim()).filter(Boolean) : [];
  return (
    <TagsInput
      label={label}
      error={error}
      value={list}
      placeholder="Type a number and press Enter"
      splitChars={[",", " "]}
      onChange={(tags) => {
        const nums = tags.map(Number).filter((n) => !isNaN(n));
        commit(nums.length ? nums : undefined);
      }}
    />
  );
}

type Row = [number | null, number | null, number | null];

/** Rows `[from, to, value]` (`core/reclassify@1`): an empty bound has no limit. */
function TableControl({ value, label, error, commit }: Props) {
  const rows: Row[] = Array.isArray(value)
    ? value.map((r) => {
        if (Array.isArray(r)) return [r[0] ?? null, r[1] ?? null, r[2] ?? null] as Row;
        const o = (r ?? {}) as { min?: number | null; max?: number | null; value?: number | null };
        return [o.min ?? null, o.max ?? null, o.value ?? null] as Row;
      })
    : [];
  const send = (next: Row[]) => commit(next.length ? next : undefined);
  const set = (i: number, j: number, v: string | number) => {
    const next = rows.map((r) => [...r] as Row);
    next[i][j] = v === "" ? null : Number(v);
    send(next);
  };
  const last = rows[rows.length - 1];
  return (
    <Box>
      <Text size="sm" fw={500} mb={4} component="div">
        {label}
      </Text>
      <Group gap={6} wrap="nowrap" mb={2}>
        {["From (included)", "To (not included)", "Becomes"].map((h) => (
          <Text key={h} size="xs" c="dimmed" flex={1}>
            {h}
          </Text>
        ))}
        <Box w={28} />
      </Group>
      <Stack gap={4}>
        {rows.map((r, i) => (
          <Group key={i} gap={6} wrap="nowrap">
            {r.map((cell, j) => (
              <NumberInput
                key={`${j}:${cell}`}
                size="xs"
                flex={1}
                hideControls
                error={error}
                placeholder={j === 2 ? "value" : j === 0 ? "lowest" : "highest"}
                defaultValue={cell ?? ""}
                onBlur={(e) => {
                  const t = e.currentTarget.value.trim();
                  if ((t === "" ? null : Number(t)) !== cell) set(i, j, t);
                }}
              />
            ))}
            <ActionIcon variant="subtle" color="gray" aria-label="Remove row" onClick={() => send(rows.filter((_, k) => k !== i))}>
              <IconX size={14} />
            </ActionIcon>
          </Group>
        ))}
      </Stack>
      <Button
        mt={6}
        size="compact-xs"
        variant="light"
        leftSection={<IconPlus size={13} />}
        onClick={() => send([...rows, [last?.[1] ?? null, null, (last?.[2] ?? 0) + 1]])}
      >
        Add a row
      </Button>
    </Box>
  );
}
