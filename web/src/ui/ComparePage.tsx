// The comparison page (`?view=compare`): two layers of the twin open in the editor, or pinned from
// its map (`compare.ts`), on two maps that move together. A curtain dragged across shows one on each side,
// side by side shows both whole, and blend lays the second over the first. The value under the
// pointer is read from both, with their difference when they are in the same units; when they
// measure the same thing in the same units one colour is one value on both. In 3D the ground of
// both maps stands on the values of a third layer (or one of the two), so a layer can be coloured
// over the heights of another.

import { ActionIcon, Box, Group, Paper, SegmentedControl, Select, Slider, Switch, Text, Tooltip } from "@mantine/core";
import { IconArrowsLeftRight, IconMountain, IconTrash } from "@tabler/icons-react";
import type { Map as MapLibre } from "maplibre-gl";
import { useEffect, useRef, useState } from "react";
import { ApiError, type Spec } from "../api";
import { delta, onPins, pins, rasterOf, removePin, sharedSpan, twinLayers, type Pin } from "../compare";
import { esc } from "../html";
import { BASES, ResultMap, type Base, type OnShow } from "../map";
import { boundsOfRaster, legendHtml, valueText, type Raster } from "../raster";
import { nearest } from "../series";

type Mode = "swipe" | "side" | "blend";

const CHOICE_KEY = "agrotwin.compare.choice";

interface Choice {
  a?: string;
  b?: string;
  mode: Mode;
  /** In 3D: the layer whose values the ground stands on, and how many times as tall. */
  relief?: boolean;
  heights?: string;
  tall?: number;
}

function remembered(): Choice {
  try {
    return { mode: "swipe", ...JSON.parse(localStorage.getItem(CHOICE_KEY) ?? "{}") };
  } catch {
    return { mode: "swipe" };
  }
}

function when(t: string | undefined): string {
  return t ? t.slice(0, 16).replace("T", " ") : "";
}

/** Whenever one map moves, the other is put where it is. */
function linked(a: MapLibre, b: MapLibre): () => void {
  let busy = false;
  const follow = (from: MapLibre, to: MapLibre) => () => {
    if (busy) return;
    busy = true;
    to.jumpTo({ center: from.getCenter(), zoom: from.getZoom(), bearing: from.getBearing(), pitch: from.getPitch() });
    busy = false;
  };
  const ab = follow(a, b);
  const ba = follow(b, a);
  a.on("move", ab);
  b.on("move", ba);
  return () => {
    a.off("move", ab);
    b.off("move", ba);
  };
}

export function ComparePage() {
  const rootA = useRef<HTMLDivElement>(null);
  const rootB = useRef<HTMLDivElement>(null);
  const probe = useRef<HTMLDivElement>(null);
  const maps = useRef<{ a: ResultMap; b: ResultMap }>();
  const [pinned, setPinned] = useState<Pin[]>(pins);
  const [ours, setOurs] = useState<Pin[]>(twinLayers);
  const [choice, setChoice] = useState<Choice>(remembered);
  const [shownA, setShownA] = useState<OnShow>();
  const [shownB, setShownB] = useState<OnShow>();
  const [base, setBase] = useState<Base>("satellite");
  const [curtain, setCurtain] = useState(50);
  const [blend, setBlend] = useState(60);
  const [same, setSame] = useState(true);
  const [linkTimes, setLinkTimes] = useState(true);
  const [error, setError] = useState<string>();
  const [loading, setLoading] = useState(false);

  useEffect(
    () =>
      onPins(() => {
        setPinned(pins());
        setOurs(twinLayers());
      }),
    [],
  );

  // For now only layers of one twin are compared: those of the twin Compare was opened from, and
  // the pins taken from it (newest first); the first two, unless others were chosen.
  const twin = ours[0]?.twin;
  const own = ours.length ? pinned.filter((p) => p.twin === twin) : pinned;
  // Each layer once: a list kept by an older editor may hold one twice, which the picker refuses.
  const list = [...new Map([...own, ...ours].map((p) => [p.key, p])).values()];
  const pinOf = (key?: string) => list.find((p) => p.key === key);
  const a = pinOf(choice.a) ?? list[1] ?? list[0];
  const b = pinOf(choice.b) ?? (list[0] !== a ? list[0] : list[1]);
  // The heights: those chosen, else an elevation in metres, else any layer in metres, else A.
  const heights =
    pinOf(choice.heights) ??
    list.find((p) => p.units === "m" && /dem|elev|height|relief/i.test(p.layer)) ??
    list.find((p) => p.units === "m") ??
    a;
  const tall = choice.tall ?? 3;

  // The pins on show, for the pointer's reading (a handler made once reads them here).
  const current = useRef<{ a: Pin; b: Pin }>();
  current.current = a && b ? { a, b } : undefined;

  useEffect(() => {
    try {
      localStorage.setItem(
        CHOICE_KEY,
        JSON.stringify({ a: a?.key, b: b?.key, mode: choice.mode, relief: choice.relief, heights: heights?.key, tall }),
      );
    } catch {
      // Storage blocked: the choice lasts while the page is open.
    }
  }, [a?.key, b?.key, choice.mode, choice.relief, heights?.key, tall]);

  useEffect(() => {
    document.title = "compare · agrotwin";
    const ma = new ResultMap(rootA.current!, undefined, setShownA);
    const mb = new ResultMap(rootB.current!, undefined, setShownB);
    maps.current = { a: ma, b: mb };
    const unlink = linked(ma.map, mb.map);
    const hide = () => {
      if (probe.current) probe.current.hidden = true;
    };
    const hover = (e: { lngLat: { lng: number; lat: number }; originalEvent: MouseEvent }) => {
      const el = probe.current;
      const now = maps.current && current.current;
      if (!el || !now) return;
      const at: [number, number] = [e.lngLat.lng, e.lngLat.lat];
      const va = ma.valueAt(at);
      const vb = mb.valueAt(at);
      if (va === undefined && vb === undefined) return hide();
      const line = (p: Pin, v: number | undefined) =>
        `<span class="who">${esc(p.label)}</span><b>${esc(v === undefined ? "–" : valueText(v))}</b>${p.units && v !== undefined && Number.isFinite(v) ? ` <span>${esc(p.units)}</span>` : ""}`;
      const d = delta(now.a, va, now.b, vb);
      el.innerHTML =
        `<div>${line(now.a, va)}</div><div>${line(now.b, vb)}</div>` +
        (d === undefined ? "" : `<div class="delta"><span class="who">B − A</span><b>${d > 0 ? "+" : ""}${esc(valueText(d))}</b>${now.a.units ? ` <span>${esc(now.a.units)}</span>` : ""}</div>`);
      el.style.transform = `translate(${e.originalEvent.clientX + 14}px, ${e.originalEvent.clientY + 14}px)`;
      el.hidden = false;
    };
    for (const m of [ma, mb]) {
      m.map.on("mousemove", hover);
      m.map.getCanvas().addEventListener("mouseleave", hide);
    }
    return () => {
      unlink();
      ma.remove();
      mb.remove();
      maps.current = undefined;
    };
  }, []);

  // Both layers fetched and drawn whenever either, or the shared colours, change.
  useEffect(() => {
    const m = maps.current;
    if (!m || !a || !b) return;
    let stale = false;
    setError(undefined);
    setLoading(true);
    Promise.all([rasterOf(a), rasterOf(b)])
      .then(async ([ra, rb]: [Raster, Raster]) => {
        if (stale) return;
        const span = same ? sharedSpan(a, ra, b, rb) : undefined;
        const spec = (p: Pin) => ({ units: p.units }) as Spec;
        await m.a.show(a.label, ra, spec(a), a.stops, span ?? a.span, a.marks);
        await m.b.show(b.label, rb, spec(b), span ? a.stops : b.stops, span ?? b.span, b.marks);
        if (stale) return;
        // One view over both, without the two maps each flying to its own.
        const [wa, sa, ea, na] = boundsOfRaster(ra);
        const [wb, sb, eb, nb] = boundsOfRaster(rb);
        m.a.map.stop();
        m.b.map.stop();
        m.a.map.fitBounds([Math.min(wa, wb), Math.min(sa, sb), Math.max(ea, eb), Math.max(na, nb)], {
          padding: 60,
          maxZoom: 18,
          duration: 0,
          // In 3D the camera stays tilted over the ground.
          pitch: choice.relief ? Math.max(m.a.map.getPitch(), 60) : m.a.map.getPitch(),
          bearing: m.a.map.getBearing(),
        });
      })
      .catch((e) => !stale && setError(e instanceof ApiError ? `${e.error.detail}: ${e.error.fix[0] ?? ""}` : String(e)))
      .finally(() => !stale && setLoading(false));
    return () => {
      stale = true;
    };
  }, [a?.key, a?.at, b?.key, b?.at, same]);

  // In 3D both maps stand on the same heights, each with its own layer lying on them.
  useEffect(() => {
    const m = maps.current;
    if (!m) return;
    const pin = choice.relief ? heights : undefined;
    if (!pin) {
      void m.a.setHeights(undefined);
      void m.b.setHeights(undefined);
      return;
    }
    let stale = false;
    rasterOf(pin)
      .then((raster) => {
        if (stale) return;
        const h = { raster, units: pin.units };
        void m.a.setHeights(h, tall);
        void m.b.setHeights(h, tall);
      })
      .catch((e) => !stale && setError(e instanceof ApiError ? `${e.error.detail}: ${e.error.fix[0] ?? ""}` : String(e)));
    return () => {
      stale = true;
    };
  }, [choice.relief, heights?.key, heights?.at]);

  useEffect(() => {
    maps.current?.a.setExaggeration(tall);
    maps.current?.b.setExaggeration(tall);
  }, [tall]);

  // How the two maps are laid out; the maps redraw at their new size.
  useEffect(() => {
    const m = maps.current;
    if (!m) return;
    m.a.map.resize();
    m.b.map.resize();
    // Blended, the second map is only its layer, over the first.
    const under = (map: MapLibre, on: boolean) => {
      const apply = () => {
        for (const k of Object.keys(BASES)) map.setLayoutProperty(k, "visibility", on && k === base ? "visible" : "none");
        for (const k of ["roads", "places"]) map.setLayoutProperty(k, "visibility", on && base === "satellite" ? "visible" : "none");
      };
      if (map.isStyleLoaded()) apply();
      else map.once("style.load", apply);
    };
    under(m.a.map, true);
    under(m.b.map, choice.mode !== "blend");
    m.b.setOpacity(choice.mode === "blend" ? blend / 100 : 0.85);
  }, [choice.mode, base, blend]);

  const showTime = (side: "a" | "b", k: number) => {
    const m = maps.current;
    if (!m) return;
    const [here, there, shownHere, shownThere] = side === "a" ? [m.a, m.b, shownA, shownB] : [m.b, m.a, shownB, shownA];
    here.showTime(k);
    const t = shownHere?.times[k];
    const other = linkTimes && shownThere && shownThere.times.length > 1 ? nearest(shownThere.times, t) : undefined;
    if (other !== undefined) there.showTime(other);
  };

  const options = [
    ...(ours.length ? [{ group: ours[0].twin ? `Twin ${ours[0].twin}` : "This twin", items: list.filter((p) => ours.includes(p)).map((p) => ({ value: p.key, label: p.layer })) }] : []),
    ...(own.length ? [{ group: "Pinned", items: own.map((p) => ({ value: p.key, label: p.label })) }] : []),
  ];
  const mode = choice.mode;

  const dragCurtain = (e: React.PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.parentElement!.getBoundingClientRect();
    e.currentTarget.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => setCurtain(Math.min(100, Math.max(0, ((ev.clientX - box.left) / box.width) * 100)));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const legend = (side: "a" | "b", pin: Pin | undefined, shown: OnShow | undefined) =>
    pin &&
    shown && (
      <Paper className="compare-legend" shadow="md" withBorder p="sm">
        <Text size="xs" fw={700} c="dimmed" mb={4}>
          {side === "a" ? "A" : "B"}
        </Text>
        <div className="legend" dangerouslySetInnerHTML={{ __html: legendHtml(shown.layer, shown.scale, shown.units) }} />
        {shown.times.length > 1 && (
          <Box mt="sm">
            <Group justify="space-between" mb={4}>
              <Text size="xs" fw={600}>
                {when(shown.times[shown.time])}
              </Text>
              <Text size="xs" c="dimmed">
                {shown.time + 1} / {shown.times.length}
              </Text>
            </Group>
            <Slider
              size="sm"
              min={0}
              max={shown.times.length - 1}
              value={shown.time}
              onChange={(k) => showTime(side, k)}
              label={(k) => when(shown.times[k])}
            />
          </Box>
        )}
        {shown.times.length === 1 && shown.times[0] && (
          <Text size="xs" c="dimmed" mt={6}>
            {when(shown.times[0])}
          </Text>
        )}
      </Paper>
    );

  const pick = (side: "a" | "b") => (
    <Group gap={2} wrap="nowrap">
      <Select
        size="xs"
        w={260}
        aria-label={side === "a" ? "Layer A" : "Layer B"}
        leftSection={<Text size="xs" fw={700}>{side === "a" ? "A" : "B"}</Text>}
        allowDeselect={false}
        searchable
        value={(side === "a" ? a : b)?.key ?? null}
        data={options}
        onChange={(v) => v && setChoice({ ...choice, [side]: v })}
      />
      {own.some((p) => p.key === (side === "a" ? a : b)?.key) && (
        <Tooltip label="Unpin this layer">
          <ActionIcon size="md" aria-label="Unpin" onClick={() => removePin((side === "a" ? a : b)!.key)}>
            <IconTrash size={15} />
          </ActionIcon>
        </Tooltip>
      )}
    </Group>
  );

  const few = list.length < 2;
  return (
    <Box className={`compare-page ${mode}`}>
      <Paper className="compare-bar" shadow="sm" withBorder px="sm" py={6}>
        <Group gap="sm" wrap="wrap">
          {pick("a")}
          <Tooltip label="Swap A and B">
            <ActionIcon size="md" aria-label="Swap A and B" onClick={() => setChoice({ ...choice, a: b?.key, b: a?.key })}>
              <IconArrowsLeftRight size={16} />
            </ActionIcon>
          </Tooltip>
          {pick("b")}
          <SegmentedControl
            size="xs"
            value={mode}
            onChange={(v) => setChoice({ ...choice, mode: v as Mode })}
            data={[
              { value: "swipe", label: "Curtain" },
              { value: "side", label: "Side by side" },
              { value: "blend", label: "Blend" },
            ]}
          />
          <SegmentedControl
            size="xs"
            value={base}
            onChange={(v) => setBase(v as Base)}
            data={[
              { value: "satellite", label: "Satellite" },
              { value: "streets", label: "Streets" },
            ]}
          />
          <Tooltip label="When both are in the same units, one colour is one value on both">
            <Switch size="xs" label="Same colours" checked={same} onChange={(e) => setSame(e.currentTarget.checked)} />
          </Tooltip>
          <Tooltip label="Moving the time of one moves the other to its nearest time">
            <Switch size="xs" label="Same day" checked={linkTimes} onChange={(e) => setLinkTimes(e.currentTarget.checked)} />
          </Tooltip>
          <Tooltip label="Stand the ground on the values of a layer, with A and B coloured over it">
            <Switch size="xs" label="3D" checked={!!choice.relief} onChange={(e) => setChoice({ ...choice, relief: e.currentTarget.checked })} />
          </Tooltip>
          {choice.relief && (
            <>
              <Select
                size="xs"
                w={220}
                aria-label="Heights from"
                leftSection={<IconMountain size={14} />}
                allowDeselect={false}
                searchable
                value={heights?.key ?? null}
                data={options}
                onChange={(v) => v && setChoice({ ...choice, heights: v })}
              />
              <Tooltip label="How many times as tall the heights stand">
                <Group gap={6} wrap="nowrap" w={140}>
                  <Text size="xs" c="dimmed">
                    ×{tall}
                  </Text>
                  <Slider
                    size="xs"
                    style={{ flex: 1 }}
                    min={1}
                    max={10}
                    step={0.5}
                    value={tall}
                    onChange={(v) => setChoice({ ...choice, tall: v })}
                    label={(v) => `×${v}`}
                    color="gray"
                  />
                </Group>
              </Tooltip>
            </>
          )}
          {mode === "blend" && (
            <Group gap={6} wrap="nowrap" w={160}>
              <Text size="xs" c="dimmed">
                B
              </Text>
              <Slider size="xs" style={{ flex: 1 }} value={blend} onChange={setBlend} label={(v) => `${v} %`} color="gray" />
            </Group>
          )}
          {loading && (
            <Text size="xs" c="dimmed">
              Reading the layers…
            </Text>
          )}
        </Group>
        {error && (
          <Text size="xs" c="red" mt={4}>
            {error}
          </Text>
        )}
      </Paper>

      <div className="compare-maps">
        <div className="compare-side a map-pane" ref={rootA} />
        <div
          className="compare-side b map-pane"
          ref={rootB}
          style={mode === "swipe" ? { clipPath: `inset(0 0 0 ${curtain}%)` } : undefined}
        />
        {mode === "swipe" && (
          <div className="compare-curtain" style={{ left: `${curtain}%` }} onPointerDown={dragCurtain}>
            <span>
              <IconArrowsLeftRight size={14} />
            </span>
          </div>
        )}
        {few && (
          <Paper className="compare-empty" shadow="md" withBorder p="lg">
            <Text fw={600} mb={6}>
              Two layers are needed to compare them
            </Text>
            <Text size="sm" c="dimmed">
              Open Compare from the editor's map to pick any two layers of the twin open. To keep a layer as it is now and
              compare it after a change, show it on the map and click the pin next to its legend.
            </Text>
          </Paper>
        )}
        <div className="compare-legends">
          {legend("a", a, shownA)}
          {legend("b", b, shownB)}
        </div>
      </div>
      <div className="probe compare-probe" ref={probe} hidden />
    </Box>
  );
}
