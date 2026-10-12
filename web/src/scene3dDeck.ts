// Draws the scene's things over the map in 3D with deck.gl, in the map's own canvas (so the
// relief hides what is behind a hill): trees as a trunk and a crown, drippers wetting the ground, buildings
// standing, pipes on the ground, ponds in their banks, pumps, and the machines: centre pivots
// turning and lateral moves travelling while their sprinklers water. Each thing stands on the
// ground's height where it is, read from the map's relief. A machine moves, and water flows in a
// pipe, only while the map shows a layer computed from it (what it applies, its speed, its
// pump's power); on the others it stands still.

import { MapboxOverlay } from "@deck.gl/mapbox";
import { ColumnLayer, PathLayer, PolygonLayer, ScatterplotLayer } from "@deck.gl/layers";
import { SimpleMeshLayer } from "@deck.gl/mesh-layers";
import type { Layer } from "@deck.gl/core";
import { SphereGeometry } from "@luma.gl/engine";
import type { GeoJSONSource, Map as MapLibre } from "maplibre-gl";
import { densify, distance, noThings, offset, SPEEDUP, type Building, type Dripper, type Linear, type Lnglat, type Pivot, type Pump, type Rgb, type Things, type Tree, type Tube, type Water } from "./scene3d";

/** A crown: a sphere of radius 1, stretched to each tree. */
const CROWN = new SphereGeometry({ nlat: 10, nlong: 14, radius: 1 });

/** About how many metres a pivot's span is: its towers stand evenly at about this apart. */
const SPAN = 55;

/** How far a span's truss rises above the line between two towers, m. */
const ARCH = 1.4;

/** The map's own layer of the ground pivots have watered. */
const WET = "scene-wet";

/** A pipe lies this far above the ground, so the relief does not swallow it. */
const ABOVE = 0.15;

/** The ground a dripper wets round it, m of radius (a loam's 4 L/h at the surface). */
const WETTED = 0.32;

/** Frames a second while a pivot turns: the map is drawn no more often. */
const FPS = 30;

/** A pivot's ground is read once every degree and every few metres out from its centre. */
const RING = 3;

type Xyz = [number, number, number];

export class Scene3D {
  private overlay: MapboxOverlay;
  private things: Things = noThings();
  private frame = 0;
  private started = performance.now();
  private drawn = 0;
  /** The ground's height under each place, read once the relief is there. */
  private heights = new Map<string, number>();
  /** The ground under each pivot, every degree and every `RING` metres out (NaN: not read yet). */
  private polar = new Map<Pivot, Float32Array>();
  /** The ground under each lateral move's way, every `RING` metres along and across (NaN: not read yet). */
  private ways = new Map<Linear, Float32Array>();
  /** The nodes the layer on show is computed from: what is drawn from them moves. */
  private moving = new Set<string>();
  /** The layers of what stands still, made again only when the ground is read again. */
  private still: Layer[] = [];
  /** When the watered ground was last laid, in seconds of the animation. */
  private draped = -1;
  private waiting: ReturnType<typeof setTimeout> | undefined;
  /** Counts the times the ground was read again: what stands on it is placed again. */
  private version = 0;
  /** Whether some ground was asked for before the relief under it came. */
  private missed = false;
  /** Times in a row things stood again for ground that had not come (some may be off screen, where it never comes). */
  private tries = 0;

  constructor(private map: MapLibre) {
    exposeCamera(map);
    this.overlay = new MapboxOverlay({
      interleaved: true,
      layers: [],
      // A tree or a dripper says what its colour says.
      getTooltip: ({ object }) => (object && typeof object.about === "string" ? object.about : null),
    });
    map.addControl(this.overlay);
    // The relief arrives tile by tile, finer as the map zooms in: once it has, things stand again on it.
    map.on("sourcedata", this.reliefCame);
  }

  remove(): void {
    cancelAnimationFrame(this.frame);
    clearTimeout(this.waiting);
    this.map.off("sourcedata", this.reliefCame);
    this.map.removeControl(this.overlay);
    if (this.map.getLayer(WET)) this.map.removeLayer(WET);
    if (this.map.getSource(WET)) this.map.removeSource(WET);
  }

  /** The things to draw (none: nothing drawn, nothing animated). */
  set(things: Things): void {
    this.things = things;
    this.restand();
    this.play();
  }

  /** The nodes the layer on show is computed from (none: every machine stands still). */
  setMoving(nodes: Set<string>): void {
    this.moving = nodes;
    this.play();
  }

  /** Animates while something moves; otherwise draws once, the machines parked. */
  private play(): void {
    cancelAnimationFrame(this.frame);
    const { pivots, linears, tubes } = this.things;
    if ([...pivots, ...linears, ...tubes].some((x) => this.moving.has(x.node))) this.animate();
    else this.draw();
  }

  /** Reads the ground again and stands everything on it. */
  private restand(): void {
    this.heights.clear();
    this.polar.clear();
    this.ways.clear();
    this.version++;
    this.missed = false;
    this.still = this.stillLayers();
    this.draw();
    // Layers read their positions lazily, when the map first draws them.
    requestAnimationFrame(() => this.missed && this.tries++ < 6 && this.retry());
  }

  /** Stands things again a little later, when some of the ground was not there yet. */
  private retry(): void {
    clearTimeout(this.waiting);
    this.waiting = setTimeout(() => this.restand(), 500);
  }

  private reliefCame = (e: { sourceId?: string; isSourceLoaded?: boolean }) => {
    if (e.sourceId !== "relief" || !this.any()) return;
    // Tiles come in bursts: stand things again once, when the burst is over.
    this.tries = 0;
    this.retry();
  };

  /**
   * The ground each pivot has watered this lap, laid on the relief by the map itself (a flat
   * polygon would cut through the hills), redrawn four times a second.
   */
  private drape(rings: Lnglat[][], t: number): void {
    if (t - this.draped < 0.25 && rings.length) return;
    this.draped = t;
    const data = { type: "FeatureCollection", features: rings.map((r) => ({ type: "Feature", properties: {}, geometry: { type: "Polygon", coordinates: [r] } })) };
    const source = this.map.getSource(WET) as GeoJSONSource | undefined;
    if (source) {
      source.setData(data as never);
      return;
    }
    if (!rings.length) return;
    this.map.addSource(WET, { type: "geojson", data: data as never });
    this.map.addLayer({ id: WET, type: "fill", source: WET, paint: { "fill-color": "#2f74c8", "fill-opacity": 0.28 } }, this.map.getLayer("fields-fill") ? "fields-fill" : undefined);
  }

  private any(): boolean {
    const t = this.things;
    return Object.values(t).some((xs: unknown[]) => xs.length > 0);
  }

  private animate = (now = performance.now()) => {
    if (now - this.drawn >= 1000 / FPS - 2) {
      this.drawn = now;
      this.draw();
    }
    this.frame = requestAnimationFrame(this.animate);
  };

  /** The ground's height at a place, in metres (0 without relief). */
  private ground(at: Lnglat): number {
    if (!this.map.getTerrain()) return 0;
    const key = `${at[0].toFixed(6)},${at[1].toFixed(6)}`;
    let h = this.heights.get(key);
    if (h === undefined) {
      const read = this.map.queryTerrainElevation(at);
      // Where the relief has not come yet, the ground is read again when it comes.
      if (read === null || read === undefined) {
        this.missed = true;
        return 0;
      }
      h = read;
      this.heights.set(key, h);
    }
    return h;
  }

  /** The ground under a pivot `m` metres out at `angle`: read once per degree and ring, however long it turns. */
  private groundAround(p: Pivot, angle: number, m: number): number {
    if (!this.map.getTerrain()) return 0;
    const rings = Math.ceil(p.radius / RING) + 1;
    let table = this.polar.get(p);
    if (!table) this.polar.set(p, (table = new Float32Array(360 * rings).fill(Number.NaN)));
    const deg = ((Math.round((angle * 180) / Math.PI) % 360) + 360) % 360;
    const ring = Math.min(rings - 1, Math.round(m / RING));
    const i = deg * rings + ring;
    if (Number.isNaN(table[i])) {
      const a = (deg * Math.PI) / 180;
      const read = this.map.queryTerrainElevation(offset(p.centre, Math.sin(a) * ring * RING, Math.cos(a) * ring * RING));
      if (read === null || read === undefined) {
        this.missed = true;
        return 0;
      }
      table[i] = read;
    }
    return table[i];
  }

  /** The ground under a lateral move `along` metres down its way and `across` metres out: read once every `RING` metres. */
  private groundOnWay(l: Linear, along: number, across: number): number {
    if (!this.map.getTerrain()) return 0;
    const length = distance(l.from, l.to);
    const reach = distance(l.from, l.across);
    const rows = Math.ceil(length / RING) + 1;
    const cols = Math.ceil(reach / RING) + 1;
    let table = this.ways.get(l);
    if (!table) this.ways.set(l, (table = new Float32Array(rows * cols).fill(Number.NaN)));
    const row = Math.max(0, Math.min(rows - 1, Math.round(along / RING)));
    const col = Math.max(0, Math.min(cols - 1, Math.round(across / RING)));
    const i = row * cols + col;
    if (Number.isNaN(table[i])) {
      const read = this.map.queryTerrainElevation(onWay(l, (row * RING) / Math.max(length, 1e-9), (col * RING) / Math.max(reach, 1e-9)));
      if (read === null || read === undefined) {
        this.missed = true;
        return 0;
      }
      table[i] = read;
    }
    return table[i];
  }

  private draw(): void {
    const t = (performance.now() - this.started) / 1000;
    const { pivots, linears, tubes } = this.things;
    const wet: Lnglat[][] = [];
    const layers = [...this.still, ...this.flows(tubes.filter((p) => this.moving.has(p.node)), t)];
    if (pivots.length) layers.push(...this.pivots(pivots, t, wet));
    if (linears.length) layers.push(...this.linears(linears, t, wet));
    this.drape(wet, t);
    this.overlay.setProps({ layers });
  }

  /** Water flowing down each pipe that feeds what the map shows: drops running from its start to its end. */
  private flows(tubes: Tube[], t: number): Layer[] {
    if (!tubes.length) return [];
    const drops: Xyz[] = [];
    for (const p of tubes) {
      const path = densify(p.path, 4);
      for (let k = 0; k < path.length; k += 3) {
        const i = Math.floor(k + ((t * 6) % 3));
        const at = path[Math.min(i, path.length - 1)];
        drops.push(at3(at, this.ground(at) + ABOVE + p.width / 2 + 0.1));
      }
    }
    return [
      new ScatterplotLayer<Xyz>({
        id: "scene-tube-flow",
        data: drops,
        getPosition: (d) => d,
        getRadius: 0.5,
        radiusMinPixels: 1.6,
        getFillColor: [120, 190, 255, 230],
        updateTriggers: { getPosition: t },
      }),
    ];
  }

  /**
   * The layers of what stands still: made once each time the ground is read. Their data stay the
   * same, so each says to read its places again when the ground's version changes (deck.gl would
   * keep where they stood before the relief came, under it).
   */
  private stillLayers(): Layer[] {
    const { trees, drippers, buildings, tubes, waters, pumps } = this.things;
    const layers: Layer[] = [];
    if (waters.length) layers.push(...this.waters(waters));
    if (pumps.length) layers.push(...this.pumps(pumps));
    if (buildings.length) {
      layers.push(
        new PolygonLayer<Building>({
          id: "scene-buildings",
          data: buildings,
          extruded: true,
          wireframe: true,
          getPolygon: (b) => {
            const floor = Math.min(...b.rings[0].map((q) => this.ground(q)));
            return b.rings.map((r) => r.map((p) => [p[0], p[1], floor]));
          },
          getElevation: (b) => b.height,
          getFillColor: (b) => b.colour,
          getLineColor: [90, 90, 90],
          material: { ambient: 0.5, diffuse: 0.6, shininess: 12 },
          updateTriggers: { getPolygon: this.version },
      }),
      );
    }
    if (tubes.length) {
      layers.push(
        new PathLayer<Tube>({
          id: "scene-tubes",
          data: tubes,
          getPath: (p) => densify(p.path).map((q): Xyz => [q[0], q[1], this.ground(q) + ABOVE]),
          getWidth: (p) => p.width,
          widthUnits: "meters",
          widthMinPixels: 1.5,
          billboard: false,
          capRounded: true,
          jointRounded: true,
          getColor: (p) => p.colour,
          updateTriggers: { getPath: this.version },
      }),
      );
    }
    if (drippers.length) layers.push(...this.drippers(drippers));
    if (trees.length) layers.push(...this.trees(trees));
    return layers;
  }

  private trees(trees: Tree[]): Layer[] {
    return [
      new ColumnLayer<Tree>({
        id: "scene-trunks",
        data: trees,
        diskResolution: 8,
        radius: 0.18,
        extruded: true,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at)],
        getElevation: (d) => d.height * 0.4,
        getFillColor: [96, 72, 52],
        updateTriggers: { getPosition: this.version },
      }),
      new SimpleMeshLayer<Tree>({
        id: "scene-crowns",
        data: trees,
        mesh: CROWN,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at) + d.height * 0.66],
        getScale: (d) => [d.crown / 2, d.crown / 2, d.height * 0.34],
        getColor: (d) => d.colour,
        material: { ambient: 0.45, diffuse: 0.7, shininess: 4 },
        pickable: true,
        updateTriggers: { getPosition: this.version },
      }),
    ];
  }

  /** Each pond: its water at the lowest of its banks' ground, and its banks round it. */
  private waters(waters: Water[]): Layer[] {
    const level = (w: Water) => Math.min(...w.rings[0].map((q) => this.ground(q))) + 0.25;
    return [
      // A flat polygon lies at no height, under the relief: the water is a thin slab at its level.
      new PolygonLayer<Water>({
        id: "scene-water",
        data: waters,
        extruded: true,
        getPolygon: (w) => w.rings.map((r) => r.map((p) => [p[0], p[1], level(w) - 0.3])),
        getElevation: 0.3,
        getFillColor: (w) => [w.colour[0], w.colour[1], w.colour[2], 235],
        material: { ambient: 0.6, diffuse: 0.5, shininess: 64 },
        updateTriggers: { getPolygon: this.version },
      }),
      new PathLayer<Water>({
        id: "scene-water-banks",
        data: waters,
        getPath: (w) => densify(w.rings[0], 4).map((q): Xyz => [q[0], q[1], Math.max(this.ground(q), level(w)) + 0.5]),
        getWidth: 2.5,
        widthUnits: "meters",
        widthMinPixels: 2,
        billboard: false,
        jointRounded: true,
        getColor: [150, 128, 96],
        updateTriggers: { getPath: this.version },
      }),
    ];
  }

  /** Each pump: its house, and the pump in its colour beside it. */
  private pumps(pumps: Pump[]): Layer[] {
    return [
      new ColumnLayer<Pump>({
        id: "scene-pump-houses",
        data: pumps,
        diskResolution: 4,
        angle: 45,
        extruded: true,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at)],
        radius: side(pumps) / Math.SQRT2,
        getElevation: (d) => Math.max(2.2, d.size * 0.8),
        getFillColor: [222, 214, 196],
        material: { ambient: 0.5, diffuse: 0.6, shininess: 8 },
        updateTriggers: { getPosition: this.version },
      }),
      new ColumnLayer<Pump>({
        id: "scene-pump-roofs",
        data: pumps,
        diskResolution: 4,
        angle: 45,
        extruded: true,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at) + Math.max(2.2, d.size * 0.8)],
        radius: (side(pumps) / Math.SQRT2) * 1.15,
        getElevation: 0.35,
        getFillColor: (d) => d.colour,
        updateTriggers: { getPosition: this.version },
      }),
    ];
  }

  /** Each dripper: the ground it wets, in the colour of what it gives, and the emitter on its lateral above it. */
  private drippers(drippers: Dripper[]): Layer[] {
    return [
      new ScatterplotLayer<Dripper>({
        id: "scene-dripper-wet",
        data: drippers,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at) + ABOVE - 0.03],
        getRadius: WETTED,
        radiusMinPixels: 1.5,
        getFillColor: (d) => [d.colour[0], d.colour[1], d.colour[2], 190],
        pickable: true,
        updateTriggers: { getPosition: this.version },
      }),
      new ScatterplotLayer<Dripper>({
        id: "scene-drippers",
        data: drippers,
        getPosition: (d) => [d.at[0], d.at[1], this.ground(d.at) + ABOVE + 0.03],
        getRadius: 0.06,
        radiusMinPixels: 0.8,
        radiusMaxPixels: 4,
        getFillColor: [24, 24, 28],
        updateTriggers: { getPosition: this.version },
      }),
    ];
  }

  /** Each pivot: its centre, its spans arching between the towers, and, while it turns, the sprinklers' water under them and the circle watered so far (added to `wet`). */
  private pivots(pivots: Pivot[], t: number, wet: Lnglat[][]): Layer[] {
    type Arm = { pivot: Pivot; path: Xyz[]; towers: Xyz[]; spray: Xyz[] };
    const arms: Arm[] = pivots.map((p) => {
      const turning = this.moving.has(p.node);
      const angle = turning ? ((t * SPEEDUP) / p.lap) * 2 * Math.PI : 0;
      const along = (m: number): Lnglat => offset(p.centre, Math.sin(angle) * m, Math.cos(angle) * m);
      const under = (m: number) => this.groundAround(p, angle, m);
      const top = under(0) + p.height + 1;
      const { path, towers } = arm(top, p.height, p.radius, p.towers ?? evenly(p.radius), along, under);
      const spray = turning ? sprinkle(p.radius, p.height, t, along, under) : [];
      if (turning) {
        // The watered part of the circle: from where the arm started to where it is now.
        const sweep = angle % (2 * Math.PI);
        const ring: Lnglat[] = [p.centre];
        for (let k = 0; k <= 48; k++) {
          const a = (sweep * k) / 48;
          ring.push(offset(p.centre, Math.sin(a) * p.radius, Math.cos(a) * p.radius));
        }
        wet.push([...ring, p.centre]);
      }
      return { pivot: p, path, towers, spray };
    });
    return [
      new ColumnLayer<Pivot>({
        id: "scene-pivot-centres",
        data: pivots,
        diskResolution: 12,
        radius: 1.6,
        getPosition: (p) => at3(p.centre, this.groundAround(p, 0, 0)),
        getElevation: (p) => p.height + 1.5,
        getFillColor: (p) => p.colour,
        updateTriggers: { getPosition: this.version },
      }),
      ...machineLayers("pivot", arms.map((a) => ({ colour: a.pivot.colour, height: a.pivot.height, path: a.path, towers: a.towers, spray: a.spray })), t),
    ];
  }

  /**
   * Each lateral move: its cart on its way, its spans arching out between the towers, and, while
   * it travels, the sprinklers' water under them and the strip watered this pass (added to
   * `wet`). It goes to the end of its way and back, a pass each way.
   */
  private linears(linears: Linear[], t: number, wet: Lnglat[][]): Layer[] {
    const parts = linears.map((l) => {
      const going = this.moving.has(l.node);
      const length = distance(l.from, l.to);
      const reach = distance(l.from, l.across);
      // There and back: 0 to 1 down its way, then 1 to 0.
      const run = going ? ((t * SPEEDUP) / l.pass) % 2 : 0;
      const f = run <= 1 ? run : 2 - run;
      const along = (m: number): Lnglat => onWay(l, f, m / Math.max(reach, 1e-9));
      const under = (m: number) => this.groundOnWay(l, f * length, m);
      const cart = along(0);
      const top = under(0) + l.height + 1;
      const { path, towers } = arm(top, l.height, reach, l.towers ?? evenly(reach), along, under);
      const spray = going ? sprinkle(reach, l.height, t, along, under) : [];
      if (going) {
        // The strip watered this pass: from where it set off to where it is.
        const start = run <= 1 ? 0 : 1;
        wet.push([onWay(l, start, 0), onWay(l, f, 0), onWay(l, f, 1), onWay(l, start, 1), onWay(l, start, 0)]);
      }
      return { linear: l, cart: at3(cart, under(0)), path, towers, spray };
    });
    return [
      new ColumnLayer<(typeof parts)[number]>({
        id: "scene-linear-carts",
        data: parts,
        diskResolution: 4,
        angle: 45,
        radius: 2.2,
        getPosition: (d) => d.cart,
        getElevation: (d) => d.linear.height + 1.5,
        getFillColor: (d) => d.linear.colour,
        updateTriggers: { getPosition: t },
      }),
      ...machineLayers("linear", parts.map((d) => ({ colour: d.linear.colour, height: d.linear.height, path: d.path, towers: d.towers, spray: d.spray })), t),
    ];
  }
}

/** A machine's arm: where it is drawn, its towers and its sprinklers' water. */
type Arm3d = { colour: Rgb; height: number; path: Xyz[]; towers: Xyz[]; spray: Xyz[] };

/**
 * The truss of a machine reaching `reach` metres out from `top` (its pivot point or its cart),
 * arching between towers `towers` metres out and on to its end: `along(m)` is the place `m`
 * metres out, `under(m)` the ground there.
 */
function arm(top: number, height: number, reach: number, towers: number[], along: (m: number) => Lnglat, under: (m: number) => number): { path: Xyz[]; towers: Xyz[] } {
  const stops = [...towers.filter((m) => m > 0 && m < reach - 0.5), reach];
  const path: Xyz[] = [at3(along(0), top)];
  const out: Xyz[] = [];
  let [was, from] = [0, top];
  stops.forEach((m, k) => {
    const last = k === stops.length - 1 && !towers.some((x) => Math.abs(x - reach) < 0.5);
    // Past the last tower the overhang reaches on level, with no tower under it.
    const to = last ? from - 0.3 : under(m) + height;
    for (let f = 1; f <= 8; f++) path.push(at3(along(was + ((m - was) * f) / 8), from + ((to - from) * f) / 8 + (last ? 0 : ARCH * Math.sin((Math.PI * f) / 8))));
    if (!last) out.push(at3(along(m), to));
    [was, from] = [m, to];
  });
  return { path, towers: out };
}

/** The sprinklers' water falling from the arm, every 3 m out. */
function sprinkle(reach: number, height: number, t: number, along: (m: number) => Lnglat, under: (m: number) => number): Xyz[] {
  const spray: Xyz[] = [];
  for (let m = 4; m < reach; m += 3) {
    const phase = (t * 1.6 + m * 0.37) % 1;
    spray.push(at3(along(m), under(m) + (height - 0.5) * (1 - phase)));
  }
  return spray;
}

/** The arms, the towers and the water of a kind of machine. */
function machineLayers(kind: string, arms: Arm3d[], t: number): Layer[] {
  const towers = arms.flatMap((a) => a.towers.map((x) => ({ at: x, colour: a.colour, floor: x[2] - a.height })));
  return [
    new PathLayer<Arm3d>({
      id: `scene-${kind}-arms`,
      data: arms,
      getPath: (a) => a.path,
      getWidth: 1,
      widthUnits: "meters",
      widthMinPixels: 3,
      billboard: false,
      jointRounded: true,
      getColor: (a) => a.colour,
      updateTriggers: { getPath: t },
    }),
    new ColumnLayer<{ at: Xyz; colour: Rgb; floor: number }>({
      id: `scene-${kind}-towers`,
      data: towers,
      diskResolution: 4,
      radius: 1,
      getPosition: (d) => [d.at[0], d.at[1], d.floor],
      getElevation: (d) => d.at[2] - d.floor,
      getFillColor: (d) => d.colour,
      updateTriggers: { getPosition: t, getElevation: t },
    }),
    new ScatterplotLayer<Xyz>({
      id: `scene-${kind}-spray`,
      data: arms.flatMap((a) => a.spray),
      getPosition: (d) => d,
      getRadius: 0.9,
      radiusMinPixels: 1.8,
      getFillColor: [170, 215, 255, 200],
      updateTriggers: { getPosition: t },
    }),
  ];
}

/** Towers about every `SPAN` metres over `reach`, the last at its end. */
function evenly(reach: number): number[] {
  const n = Math.max(1, Math.round(reach / SPAN));
  return Array.from({ length: n }, (_, k) => (reach * (k + 1)) / n);
}

/** The place a lateral move reaches: `f` of the way down its way, `g` of the way out along its spans. */
function onWay(l: Linear, f: number, g: number): Lnglat {
  return [
    l.from[0] + (l.to[0] - l.from[0]) * f + (l.across[0] - l.from[0]) * g,
    l.from[1] + (l.to[1] - l.from[1]) * f + (l.across[1] - l.from[1]) * g,
  ];
}

/** The widest pump house: a layer draws them all one size. */
function side(pumps: Pump[]): number {
  return Math.max(...pumps.map((p) => p.size));
}

function at3(p: Lnglat, z: number): Xyz {
  return [p[0], p[1], z];
}

/**
 * deck.gl reads the camera's height over the ground and the canvas height from `map.transform`,
 * which MapLibre 6 keeps under another name in its built bundle: the same, from its public API.
 */
function exposeCamera(map: MapLibre): void {
  const m = map as unknown as { transform?: unknown };
  if (m.transform) return;
  Object.defineProperty(map, "transform", {
    configurable: true,
    get: () => ({ elevation: map.getCenterElevation(), height: map.getCanvas().clientHeight }),
  });
}
