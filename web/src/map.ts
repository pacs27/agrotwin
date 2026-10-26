// The map: a layer's values as the engine computed them (its own pixels, one image per block of
// the grid, pinned where the engine says; the value under the pointer is read from those same
// pixels), the shapes of the graph (their geometry is the engine's, in their specs), drawing a
// new one, and editing the selected one's corners (`edit.ts`). In 3D the camera tilts over the
// ground's relief, and a layer's pixels can stand as columns as tall as their values.

import { LngLatBounds, Map as MapLibre, NavigationControl, setWorkerUrl, type GeoJSONSource, type ImageSource, type PointLike } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import worker from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import type { Geometry, Spec } from "./api";
import { SHAPE_COLOR } from "./colors";
import { editParam, handles, insertCorner, moveCorner, outline, removeCorner, type Handle } from "./edit";
import { heightTiles, type Heights } from "./heights";
import { Ruler, type Measured } from "./measure";
import { esc } from "./html";
import {
  blocks,
  boundsOfRaster,
  cellAt,
  cellCorners,
  colourOf,
  paint,
  scaleOf,
  labelText,
  withLabels,
  type Block,
  type Raster,
  type Scale,
} from "./raster";
import { nearest } from "./series";
import { noThings, type Things } from "./scene3d";
import { Scene3D } from "./scene3dDeck";
import { boundsOf, DRAWN, type ShapeKind } from "./shapes";
import type { Graph } from "./graph";

type Fc = { type: "FeatureCollection"; features: unknown[] };

/** What a drawing on the map makes: a polygon, a line, or a point or several. */
type Drawn = { type: "Polygon" | "LineString" | "Point" | "MultiPoint"; coordinates: unknown };

// MapLibre's worker, bundled by Vite next to the page.
setWorkerUrl(worker);

const EMPTY: Fc = { type: "FeatureCollection", features: [] };

export const BASES = {
  satellite: {
    tiles: ["https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}"],
    attribution: "Imagery © Esri, Maxar, Earthstar Geographics",
  },
  streets: {
    tiles: ["https://tile.openstreetmap.org/{z}/{x}/{y}.png"],
    attribution: "© OpenStreetMap contributors",
  },
};

export type Base = keyof typeof BASES;

/** Roads and place names laid over the imagery, so the satellite map reads as a hybrid one. */
const LABELS = {
  roads: {
    tiles: ["https://server.arcgisonline.com/ArcGIS/rest/services/Reference/World_Transportation/MapServer/tile/{z}/{y}/{x}"],
    attribution: "Labels © Esri",
  },
  places: {
    tiles: [
      "https://server.arcgisonline.com/ArcGIS/rest/services/Reference/World_Boundaries_and_Places/MapServer/tile/{z}/{y}/{x}",
    ],
    attribution: "Labels © Esri",
  },
};

/** The ground's relief in 3D: global elevation tiles (Terrarium encoding, no key needed). */
const RELIEF = {
  tiles: ["https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"],
  encoding: "terrarium",
  tileSize: 256,
  maxzoom: 15,
  attribution: "Elevation: Mapzen Terrain Tiles (SRTM, GMTED, NED, ETOPO1 and others)",
} as const;

/** How far the camera tilts in 3D, in degrees. */
const TILT = 60;

/** Columns are drawn up to this many pixels; a larger layer stays flat. */
const MAX_COLUMNS = 120_000;

/** What the map's controls show about the layer on show; `undefined` when there is none. */
export interface OnShow {
  layer: string;
  units: string;
  scale: Scale;
  times: (string | undefined)[];
  time: number;
}

/** What a layer on show is: its pixels, how they are coloured, and what to call them. */
interface Shown {
  layer: string;
  units: string;
  raster: Raster;
  blocks: Block[];
  scale: Scale;
  /** Names of the whole values of a map of classes, for the legend and the value under the pointer. */
  labels?: Record<string, string>;
  time: number;
  /** Drawn as a dot at each pixel that is not 0 (what a count counted), not as an image. */
  marks: boolean;
}

export class ResultMap {
  readonly map: MapLibre;
  /** Measuring a distance or an area by clicking on the map. */
  readonly ruler: Ruler;
  private shown: Shown | undefined;
  /** The time chosen last (ISO 8601): a layer put on show opens at its time nearest to it. */
  at: string | undefined;
  private sources: string[] = [];
  private opacity = 0.85;
  private probe: HTMLElement;
  private styled: Promise<void>;
  private drawing:
    | { kind: ShapeKind; points: number[][]; done: (p: Drawn | undefined) => void; onShape?: (p: Drawn) => void }
    | undefined;
  private shapes = new Map<string, Geometry>();
  /** What the map draws as fields, by node; the one being edited is redrawn as it moves. */
  private outlines: { id: string; geometry: unknown }[] = [];
  private selected: string | undefined;
  /** The selected node's polygon param, edited with handles on its corners and sides. */
  private editing: { id: string; param: string; value: unknown } | undefined;
  /** A handle being dragged: the value when it was picked up, and where it is now. */
  private dragging: { handle: Handle; from: unknown; value: unknown } | undefined;
  /** The bounds the map last zoomed to for a layer: steps on the same grid keep the view. */
  private fitted = "";
  /** Whether the layer on show stands as columns as tall as its values (in 3D). */
  private columns = false;
  /** Whether the ground takes the global relief (3D), and how many times as tall it stands. */
  private relief = false;
  private tall = 1;
  /** The twin's `scene:` standing on the ground (made the first time there is one). */
  private scene3d: Scene3D | undefined;

  /**
   * `pick(id)` is called when a shape is clicked on the map, `onShow` whenever the layer on show
   * or its time changes, `reshape` when a polygon's corners were edited on the map.
   */
  constructor(
    root: HTMLElement,
    pick: (id: string) => void = () => {},
    private onShow: (shown: OnShow | undefined) => void = () => {},
    private reshape: (id: string, param: string, value: unknown) => void = () => {},
    onMeasure: (m: Measured | undefined) => void = () => {},
  ) {
    const el = document.createElement("div");
    el.className = "map";
    root.append(el);
    this.map = new MapLibre({
      container: el,
      style: {
        version: 8,
        sources: Object.fromEntries(
          Object.entries({ ...BASES, ...LABELS }).map(([k, b]) => [k, { type: "raster", tileSize: 256, maxzoom: 19, ...b }]),
        ),
        layers: [
          { id: "satellite", type: "raster", source: "satellite" },
          { id: "roads", type: "raster", source: "roads" },
          { id: "places", type: "raster", source: "places" },
          { id: "streets", type: "raster", source: "streets", layout: { visibility: "none" } },
        ],
      },
      center: [-4.8, 37.9],
      zoom: 5,
      // Tilt down to near the horizon, so slopes read from the side in 3D (the default stops at 60).
      maxPitch: 85,
      attributionControl: { compact: true },
    });
    this.map.addControl(new NavigationControl({ showCompass: false }), "bottom-right");
    this.ruler = new Ruler(this.map, onMeasure);
    let styled = () => {};
    this.styled = new Promise((r) => (styled = r));
    // The style is inline, so its sources can be added before the first tiles arrive.
    this.map.once("style.load", () => {
      this.map.addSource("fields", { type: "geojson", data: EMPTY as never });
      this.map.addSource("cell", { type: "geojson", data: EMPTY as never });
      this.map.addSource("draft", { type: "geojson", data: EMPTY as never });
      this.map.addSource("handles", { type: "geojson", data: EMPTY as never });
      this.map.addSource("marks", { type: "geojson", data: EMPTY as never });
      this.map.addSource("dots", { type: "geojson", data: EMPTY as never });
      this.map.addSource("columns", { type: "geojson", data: EMPTY as never });
      this.map.addSource("relief", { type: "raster-dem", ...RELIEF } as never);
      this.map.addLayer({
        id: "fields-fill",
        type: "fill",
        source: "fields",
        paint: { "fill-color": SHAPE_COLOR, "fill-opacity": ["case", ["get", "selected"], 0.25, 0.08] },
      });
      this.map.addLayer({
        id: "fields",
        type: "line",
        source: "fields",
        paint: {
          "line-color": SHAPE_COLOR,
          "line-width": ["case", ["get", "selected"], 3.5, 2],
          "line-dasharray": [2, 1],
        },
      });
      // Drawn points (a probe, a trap): a dot with the shapes' edge.
      this.map.addLayer({
        id: "fields-points",
        type: "circle",
        source: "fields",
        filter: ["==", ["geometry-type"], "Point"],
        paint: {
          "circle-radius": ["case", ["get", "selected"], 7, 5],
          "circle-color": SHAPE_COLOR,
          "circle-opacity": 0.6,
          "circle-stroke-color": "#fff",
          "circle-stroke-width": 1.5,
        },
      });
      // What a count counted: a dot at each of its pixels, over the fields.
      this.map.addLayer({
        id: "marks",
        type: "circle",
        source: "marks",
        paint: {
          "circle-radius": ["interpolate", ["linear"], ["zoom"], 14, 2, 17, 4, 20, 7],
          "circle-color": "#ffd166",
          "circle-stroke-color": "#1b1b1b",
          "circle-stroke-width": 1,
        },
      });
      // A points layer (each dripper of a network): a dot at each point in the colour of its value.
      // Zoomed out they blend into a surface; close in each is some 0.25 m across, so drippers
      // 0.4 m apart stand apart.
      this.map.addLayer({
        id: "dots",
        type: "circle",
        source: "dots",
        paint: {
          "circle-radius": ["interpolate", ["exponential", 2], ["zoom"], 14, 1.5, 19, 2, 20, 2.2, 22, 8],
          "circle-color": ["get", "colour"],
          "circle-opacity": this.opacity,
        },
      });
      // The layer on show in 3D: a column on each pixel, as tall as its value, in its colour.
      this.map.addLayer({
        id: "columns",
        type: "fill-extrusion",
        source: "columns",
        paint: {
          "fill-extrusion-color": ["get", "colour"],
          "fill-extrusion-height": ["get", "height"],
          "fill-extrusion-base": 0,
          "fill-extrusion-opacity": this.opacity,
        },
      });
      // The pixel under the pointer: a dark edge inside a light one reads on any colour.
      this.map.addLayer({ id: "cell-halo", type: "line", source: "cell", paint: { "line-color": "#fff", "line-width": 3 } });
      this.map.addLayer({ id: "cell", type: "line", source: "cell", paint: { "line-color": "#111", "line-width": 1.2 } });
      this.map.addLayer({ id: "draft", type: "line", source: "draft", paint: { "line-color": "#ef476f", "line-width": 2 } });
      this.map.addLayer({
        id: "draft-points",
        type: "circle",
        source: "draft",
        paint: { "circle-color": "#ef476f", "circle-radius": 4 },
      });
      // The middle of a side: small and see-through, a corner once dragged.
      this.map.addLayer({
        id: "handles-mid",
        type: "circle",
        source: "handles",
        filter: ["==", ["get", "kind"], "mid"],
        paint: {
          "circle-radius": 4,
          "circle-color": "#fff",
          "circle-opacity": 0.6,
          "circle-stroke-color": SHAPE_COLOR,
          "circle-stroke-width": 1.5,
        },
      });
      this.map.addLayer({
        id: "handles",
        type: "circle",
        source: "handles",
        filter: ["==", ["get", "kind"], "vertex"],
        paint: { "circle-radius": 6, "circle-color": "#fff", "circle-stroke-color": SHAPE_COLOR, "circle-stroke-width": 2.5 },
      });
      this.ruler.mount();
      for (const layer of ["handles", "handles-mid"]) {
        this.map.on("mousedown", layer, (e) => this.grab(e.features?.[0]?.properties, e.originalEvent));
      }
      // A double or right click on a corner drops it.
      this.map.on("dblclick", "handles", (e) => {
        e.preventDefault();
        this.drop(e.features?.[0]?.properties);
      });
      this.map.on("contextmenu", "handles", (e) => {
        e.preventDefault();
        this.drop(e.features?.[0]?.properties);
      });
      styled();
    });
    this.map.on("click", (e) => {
      if (this.ruler.active) return this.ruler.click([e.lngLat.lng, e.lngLat.lat]);
      if (this.drawing) {
        this.drawing.points.push([e.lngLat.lng, e.lngLat.lat]);
        // Once it is one (a polygon from the third corner, a line from the second, a point from
        // the first), it is already a shape: each click updates it.
        const p = drawnOf(this.drawing.kind, this.drawing.points);
        if (p) this.drawing.onShape?.(p);
        return this.drawDraft();
      }
      if (this.onHandle(e.point)) return;
      const hit = this.map.queryRenderedFeatures(around(e.point), { layers: PICKED })[0];
      const id = hit?.properties?.id;
      if (typeof id === "string" && id) pick(id);
    });
    this.map.on("mousemove", (e) => {
      if (this.ruler.active) {
        this.hover(undefined);
        return this.ruler.move([e.lngLat.lng, e.lngLat.lat]);
      }
      if (this.drawing) return;
      if (this.dragging) return this.drag([e.lngLat.lng, e.lngLat.lat]);
      const handle = this.onHandle(e.point);
      if (handle) {
        this.map.getCanvas().style.cursor = handle === "mid" ? "copy" : "move";
        return this.hover(undefined);
      }
      const onShape = this.map.queryRenderedFeatures(around(e.point), { layers: PICKED }).length > 0;
      this.map.getCanvas().style.cursor = onShape ? "pointer" : "";
      this.hover([e.lngLat.lng, e.lngLat.lat], e.point);
    });
    this.map.on("mouseup", () => this.release());
    this.map.getCanvas().addEventListener("mouseleave", () => this.hover(undefined));
    this.map.on("dblclick", (e) => {
      if (this.ruler.active) {
        e.preventDefault();
        return this.ruler.end();
      }
      if (!this.drawing) return;
      e.preventDefault();
      this.finish();
    });

    this.probe = document.createElement("div");
    this.probe.className = "probe";
    this.probe.hidden = true;
    root.append(this.probe);

    document.addEventListener("keydown", this.keys);
  }

  private keys = (e: KeyboardEvent) => {
    this.ruler.keys(e);
    if (!this.drawing) return;
    if (e.key === "Enter") this.finish();
    if (e.key === "Escape") this.finish(true);
  };

  /** The map's resources freed (its component is gone). */
  remove(): void {
    document.removeEventListener("keydown", this.keys);
    this.finish(true);
    this.scene3d?.remove();
    this.map.remove();
    this.probe.remove();
  }

  /** Satellite (with its roads and place names) or street tiles under everything. */
  setBase(base: Base): void {
    for (const k of Object.keys(BASES)) this.map.setLayoutProperty(k, "visibility", k === base ? "visible" : "none");
    for (const k of Object.keys(LABELS)) this.map.setLayoutProperty(k, "visibility", base === "satellite" ? "visible" : "none");
  }

  /** How much the values hide of the map under them, from 0 to 1. */
  setOpacity(opacity: number): void {
    this.opacity = opacity;
    if (this.map.getLayer("dots")) this.map.setPaintProperty("dots", "circle-opacity", opacity);
    if (this.map.getLayer("columns")) this.map.setPaintProperty("columns", "fill-extrusion-opacity", opacity);
    this.paintImages();
  }

  /** The layer's images: hidden when its pixels are dots (a count) or stand as columns. */
  private paintImages(): void {
    const hidden = this.shown?.marks || (this.columns && this.hasColumns());
    for (const id of this.sources) this.map.setPaintProperty(id, "raster-opacity", hidden ? 0 : this.opacity);
  }

  /**
   * 3D: the camera tilts and the ground takes its relief (the layer's pixels lie on it); off, the
   * map is flat and seen from above, and columns fall back to an image.
   */
  async setRelief(on: boolean, frame = false): Promise<void> {
    await this.ready();
    this.relief = on;
    this.terrain();
    // With things to stand on the ground, the camera tilts over all the shapes at once.
    const bounds = new LngLatBounds();
    if (on && frame) for (const g of this.shapes.values()) bounds.extend(boundsOf(g) as [number, number, number, number]);
    if (!bounds.isEmpty()) this.map.fitBounds(bounds, { padding: 60, maxZoom: 17, pitch: TILT, linear: true, duration: 900 });
    else this.map.easeTo({ pitch: on ? TILT : 0, duration: 600 });
    if (!on) this.setColumns(false);
  }

  /**
   * 3D on a layer's values (`heights.ts`): the camera tilts and the ground stands on them,
   * `exaggeration` times as tall, with the layer on show lying on it; none flattens the map.
   */
  async setHeights(h: Heights | undefined, exaggeration = this.tall): Promise<void> {
    await this.ready();
    this.tall = exaggeration;
    this.map.setTerrain(null);
    if (this.map.getSource("heights")) this.map.removeSource("heights");
    if (h) this.map.addSource("heights", { type: "raster-dem", encoding: "terrarium", tileSize: 256, ...heightTiles(h) });
    this.terrain();
    // Back on the global relief (`setRelief`) the camera stays tilted; with no relief it looks down.
    if (h && this.map.getPitch() < 10) this.map.easeTo({ pitch: TILT, duration: 600 });
    if (!h && !this.relief) this.map.easeTo({ pitch: 0, duration: 600 });
  }

  /** How many times as tall the ground stands, on a layer's heights or on the global relief. */
  setExaggeration(exaggeration: number): void {
    this.tall = exaggeration;
    this.terrain();
  }

  /** The ground: a layer's heights when there are some, else the global relief in 3D, else flat. */
  private terrain(): void {
    const source = this.map.getSource("heights") ? "heights" : this.relief ? "relief" : undefined;
    this.map.setTerrain(source ? { source, exaggeration: this.tall } : null);
  }

  /** The things of the twin's `scene:` standing on the ground (trees, pipes, pivots...); none clears them. */
  async setScene(things: Things | undefined): Promise<void> {
    await this.ready();
    if (!things && !this.scene3d) return;
    this.scene3d ??= new Scene3D(this.map);
    this.scene3d.set(things ?? noThings());
  }

  /** The nodes the layer on show is computed from: the machines among them move, the pipes flow. */
  setMoving(nodes: Set<string>): void {
    this.scene3d?.setMoving(nodes);
  }

  /** The layer on show as a column on each pixel, as tall as its value; returns whether it can. */
  setColumns(on: boolean): boolean {
    this.columns = on;
    this.drawColumns();
    this.paintImages();
    return !on || this.hasColumns();
  }

  /** Whether the layer on show can stand as columns: a grid of pixels, not too many of them. */
  hasColumns(): boolean {
    const r = this.shown?.raster;
    return !!r && !this.shown!.marks && r.step > 0 && r.width * r.height <= MAX_COLUMNS;
  }

  private drawColumns(): void {
    if (!this.map.getSource("columns")) return;
    const on = this.columns && this.hasColumns();
    this.source("columns").setData((on ? columnsOf(this.shown!, this.shown!.time) : EMPTY) as never);
  }

  /** Resolves once the style and the sources are there (`map.loaded()` is false while tiles load). */
  private ready(): Promise<void> {
    return this.styled;
  }

  private source(id: string): GeoJSONSource {
    return this.map.getSource(id) as GeoJSONSource;
  }

  /**
   * Every shape of the graph (from the engine's specs) and every `boundary` written by hand; the
   * selected node's is filled more. Returns whether there is any.
   */
  async fields(graph: Graph, specs: Record<string, Spec>, selected?: string): Promise<boolean> {
    await this.ready();
    // A corner being dragged keeps its own drawing until it is let go.
    if (this.dragging) return true;
    this.shapes = new Map(
      Object.entries(specs).flatMap(([id, s]) => (s.kind === "shape" && s.shape ? [[id, s.shape] as const] : [])),
    );
    // The fields drawn are always on the map; a shape another step makes (a buffer, a network's
    // pipes) only while its node is selected.
    const drawnBy = new Map(graph.nodes.map((n) => [n.id, n.op]));
    const drawn = [...this.shapes]
      .filter(([id]) => DRAWN[drawnBy.get(id) ?? ""] !== undefined || id === selected)
      .map(([id, geometry]) => ({ id, geometry }));
    for (const n of graph.nodes) {
      const b = n.params?.boundary as { type?: string; geometry?: unknown } | undefined;
      if (b && typeof b === "object") drawn.push({ id: n.id, geometry: (b.type === "Feature" ? b.geometry : b) as Geometry });
    }
    // The selected node's polygon is drawn from its param, as it is being edited.
    const node = graph.nodes.find((n) => n.id === selected);
    const param = editParam(node);
    this.editing = node && param ? { id: node.id, param, value: node.params![param] } : undefined;
    if (this.editing && !drawn.some((d) => d.id === this.editing!.id)) {
      drawn.push({ id: this.editing.id, geometry: outline(this.editing.value) as Geometry });
    }
    this.outlines = drawn;
    this.selected = selected;
    this.drawFields();
    return drawn.length > 0;
  }

  private drawFields(): void {
    const live = this.dragging && this.editing ? { id: this.editing.id, geometry: outline(this.dragging.value) } : undefined;
    const features = this.outlines.map(({ id, geometry }) => ({
      type: "Feature",
      properties: { id, selected: id === this.selected },
      geometry: live && live.id === id ? live.geometry : geometry,
    }));
    this.source("fields").setData({ type: "FeatureCollection", features } as never);
    const value = this.dragging?.value ?? this.editing?.value;
    const hs = this.editing && !this.drawing ? handles(value) : [];
    this.source("handles").setData({
      type: "FeatureCollection",
      features: hs.map(({ at, ...h }) => ({ type: "Feature", properties: h, geometry: { type: "Point", coordinates: at } })),
    } as never);
  }

  /** The kind of handle under a point of the screen, if any. */
  private onHandle(point: PointLike): "vertex" | "mid" | undefined {
    if (!this.editing || !this.map.getLayer("handles")) return undefined;
    const [hit] = this.map.queryRenderedFeatures(point, { layers: ["handles", "handles-mid"] });
    return hit?.properties?.kind;
  }

  private grab(props: Record<string, unknown> | undefined | null, e: MouseEvent): void {
    if (!this.editing || !props || this.drawing || e.button !== 0) return;
    e.preventDefault();
    const handle = props as unknown as Handle;
    this.map.dragPan.disable();
    this.dragging = { handle, from: this.editing.value, value: this.editing.value };
  }

  private drag(at: [number, number]): void {
    const d = this.dragging!;
    d.value = d.handle.kind === "mid" ? insertCorner(d.from, d.handle, at) : moveCorner(d.from, d.handle, at);
    this.drawFields();
  }

  private release(): void {
    const d = this.dragging;
    if (!d) return;
    this.dragging = undefined;
    this.map.dragPan.enable();
    if (d.value === d.from || !this.editing) return this.drawFields();
    this.editing.value = d.value;
    this.drawFields();
    this.reshape(this.editing.id, this.editing.param, d.value);
  }

  private drop(props: Record<string, unknown> | undefined | null): void {
    if (!this.editing || !props) return;
    const value = removeCorner(this.editing.value, props as unknown as Handle);
    if (JSON.stringify(value) === JSON.stringify(this.editing.value)) return;
    this.editing.value = value;
    this.drawFields();
    this.reshape(this.editing.id, this.editing.param, value);
  }

  /** Zooms to a shape (one of the graph's), or to all of them. */
  focus(id?: string): void {
    const bounds = new LngLatBounds();
    for (const [key, g] of this.shapes) {
      if (id && key !== id) continue;
      const [w, s, e, n] = boundsOf(g);
      bounds.extend([w, s]).extend([e, n]);
    }
    if (!bounds.isEmpty()) this.map.fitBounds(bounds, { padding: 60, maxZoom: 18, duration: 600 });
  }

  /**
   * A layer's pixels, every time on one colour scale. The time on show stays when the layer before
   * had as many (comparing the steps of a twin), else its latest; the view moves only to a new place.
   * With `marks`, a dot at each pixel that is not 0 instead of the image (the trees a count found).
   */
  async show(
    layer: string,
    raster: Raster,
    spec: Spec | undefined,
    stops?: string[],
    span?: [number, number],
    marks = false,
    labels?: Record<string, string>,
  ): Promise<void> {
    await this.ready();
    const before = this.shown;
    this.clear();
    const shown: Shown = {
      layer,
      units: spec?.units && spec.units !== "1" ? spec.units : "",
      raster,
      blocks: blocks(raster),
      scale: withLabels(scaleOf(raster.steps, stops, span), labels),
      labels,
      // The day chosen (on the map, the chart), else the time on show before, else the last.
      time:
        nearest(raster.times, this.at) ??
        (before && before.raster.steps.length === raster.steps.length ? before.time : raster.steps.length - 1),
      marks,
    };
    this.shown = shown;
    shown.blocks.forEach((b, i) => {
      const id = `values-${i}`;
      this.map.addSource(id, { type: "image", coordinates: b.corners as never });
      // Bilinear between the corners, as `cellAt` reads it back; and no smoothing between pixels.
      (this.map.getSource(id) as ImageSource).setWarp("flat");
      this.map.addLayer(
        {
          id,
          type: "raster",
          source: id,
          paint: { "raster-resampling": "nearest", "raster-fade-duration": 0, "raster-opacity": 0 },
        },
        "fields-fill",
      );
      this.sources.push(id);
    });
    this.paintImages();
    this.showTime(shown.time);
    const [w, s, e, n] = boundsOfRaster(raster);
    const key = [w, s, e, n].map((v) => v.toFixed(5)).join(",");
    if (key !== this.fitted) this.map.fitBounds([w, s, e, n], { padding: 60, maxZoom: 18, duration: 600 });
    this.fitted = key;
  }

  /** The map as it is drawn now (base, layer, 3D), as a JPEG. */
  snapshot(): Promise<Blob> {
    return new Promise((resolve, reject) => {
      // The drawing buffer is cleared after each frame: read it as soon as one is drawn.
      this.map.once("render", () =>
        this.map.getCanvas().toBlob((b) => (b ? resolve(b) : reject(new Error("The map could not be drawn as an image"))), "image/jpeg", 0.92),
      );
      this.map.triggerRepaint();
    });
  }

  /** The layer on show, if any. */
  showing(): string | undefined {
    return this.shown?.layer;
  }

  /** Time `k` of the layer on show, on the same colour scale as the others. */
  showTime(k: number): void {
    const shown = this.shown;
    if (!shown) return;
    shown.time = k;
    this.at = shown.raster.times[k] ?? this.at;
    shown.blocks.forEach((b, i) => {
      const image = new ImageData(paint(shown.raster, k, b, shown.scale), b.width, b.height);
      (this.map.getSource(`values-${i}`) as ImageSource | undefined)?.updateImage({ image });
    });
    this.source("marks").setData((shown.marks ? marksOf(shown, k) : EMPTY) as never);
    this.source("dots").setData((shown.raster.step === 0 ? dotsOf(shown, k) : EMPTY) as never);
    this.drawColumns();
    this.probe.hidden = true;
    this.onShow({ layer: shown.layer, units: shown.units, scale: shown.scale, times: shown.raster.times, time: k });
  }

  /** The value of the layer on show at `[lon, lat]`, at its time on show; `undefined` off its pixels. */
  valueAt(at: [number, number]): number | undefined {
    const shown = this.shown;
    if (!shown) return undefined;
    // A points layer: the point drawn within a few pixels of there.
    if (shown.raster.step === 0) return this.map.queryRenderedFeatures(around(this.map.project(at)), { layers: ["dots"] })[0]?.properties?.value;
    const cell = cellAt(shown.blocks, at);
    return cell && shown.raster.steps[shown.time][cell[1] * shown.raster.width + cell[0]];
  }

  /** Outlines the pixel under the pointer and says its value; `undefined` when the pointer left. */
  private hover(at: [number, number] | undefined, point?: { x: number; y: number }): void {
    const shown = this.shown;
    if (shown?.raster.step === 0) return this.hoverDot(shown, point);
    const cell = shown && at ? cellAt(shown.blocks, at) : undefined;
    if (!shown || !cell || !point) {
      this.probe.hidden = true;
      if (this.map.getSource("cell")) this.source("cell").setData(EMPTY as never);
      return;
    }
    const [col, row] = cell;
    const v = shown.raster.steps[shown.time][row * shown.raster.width + col];
    const ring = cellCorners(shown.blocks, col, row)!;
    this.source("cell").setData({
      type: "FeatureCollection",
      features: [{ type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: [...ring, ring[0]] } }],
    } as never);
    const units = Number.isFinite(v) && shown.units ? ` <span>${esc(shown.units)}</span>` : "";
    const t = shown.raster.times[shown.time];
    const when = t ? ` · ${t.slice(0, 16).replace("T", " ")}` : "";
    this.probe.innerHTML = `<b>${esc(labelText(v, shown.labels))}</b>${units}<small>${esc(shown.layer)}${esc(when)}</small>`;
    this.probe.classList.toggle("nodata", !Number.isFinite(v));
    this.probe.style.transform = `translate(${point.x + 14}px, ${point.y + 14}px)`;
    this.probe.hidden = false;
  }

  /** Says the value of the point under the pointer of a points layer. */
  private hoverDot(shown: Shown, point?: { x: number; y: number }): void {
    const near = point
      ? this.map.queryRenderedFeatures(
          [
            [point.x - 4, point.y - 4],
            [point.x + 4, point.y + 4],
          ],
          { layers: ["dots"] },
        )[0]
      : undefined;
    const v = near?.properties?.value as number | undefined;
    if (!point || v === undefined) {
      this.probe.hidden = true;
      return;
    }
    const units = shown.units ? ` <span>${esc(shown.units)}</span>` : "";
    const t = shown.raster.times[shown.time];
    const when = t ? ` · ${t.slice(0, 16).replace("T", " ")}` : "";
    this.probe.innerHTML = `<b>${esc(labelText(v, shown.labels))}</b>${units}<small>${esc(shown.layer)}${esc(when)}</small>`;
    this.probe.classList.remove("nodata");
    this.probe.style.transform = `translate(${point.x + 14}px, ${point.y + 14}px)`;
    this.probe.hidden = false;
  }

  clear(): void {
    this.shown = undefined;
    this.scene3d?.setMoving(new Set());
    for (const id of this.sources) {
      if (this.map.getLayer(id)) this.map.removeLayer(id);
      if (this.map.getSource(id)) this.map.removeSource(id);
    }
    this.sources = [];
    if (this.map.getSource("marks")) this.source("marks").setData(EMPTY as never);
    if (this.map.getSource("dots")) this.source("dots").setData(EMPTY as never);
    if (this.map.getSource("columns")) this.source("columns").setData(EMPTY as never);
    this.hover(undefined);
    this.onShow(undefined);
  }

  /**
   * A polygon, a line or points clicked on the map: Enter or a double click ends it, Escape drops
   * it. `onShape` hears it each time a corner is added once it is one.
   */
  draw(kind: ShapeKind = "area", onShape?: (p: Drawn) => void): Promise<Drawn | undefined> {
    this.finish(true);
    this.map.doubleClickZoom.disable();
    this.map.getCanvas().style.cursor = "crosshair";
    const drawing = new Promise<Drawn | undefined>((done) => (this.drawing = { kind, points: [], done, onShape }));
    this.drawFields();
    return drawing;
  }

  /** Ends a drawing under way, keeping it if it has three corners. */
  endDrawing(): void {
    this.finish();
  }

  /** Drops a drawing under way. */
  stopDrawing(): void {
    this.finish(true);
  }

  private finish(cancel = false): void {
    const d = this.drawing;
    if (!d) return;
    this.drawing = undefined;
    this.map.getCanvas().style.cursor = "";
    this.source("draft").setData(EMPTY as never);
    this.drawFields();
    setTimeout(() => this.map.doubleClickZoom.enable(), 0);
    d.done(cancel ? undefined : drawnOf(d.kind, d.points));
  }

  private drawDraft(): void {
    const { kind, points: pts } = this.drawing!;
    const path = kind === "area" && pts.length > 2 ? [...pts, pts[0]] : pts;
    this.source("draft").setData({
      type: "FeatureCollection",
      features: [
        ...(kind === "point" ? [] : [{ type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: path } }]),
        ...pts.map((p) => ({ type: "Feature", properties: {}, geometry: { type: "Point", coordinates: p } })),
      ],
    } as never);
  }
}

/** A point at the middle of each pixel of time `k` that is neither 0 nor nodata, with its value. */
function marksOf(shown: Shown, k: number): Fc {
  const { raster, blocks: bs } = shown;
  const values = raster.steps[k];
  const features: unknown[] = [];
  for (let row = 0; row < raster.height; row++) {
    for (let col = 0; col < raster.width; col++) {
      const v = values[row * raster.width + col];
      if (!Number.isFinite(v) || v === 0) continue;
      const ring = cellCorners(bs, col, row);
      if (!ring) continue;
      const at = [ring.reduce((s, p) => s + p[0], 0) / ring.length, ring.reduce((s, p) => s + p[1], 0) / ring.length];
      features.push({ type: "Feature", properties: { value: v }, geometry: { type: "Point", coordinates: at } });
    }
  }
  return { type: "FeatureCollection", features };
}

/** A points layer's points at time `k`, each with its value and colour; nodata ones left out. */
function dotsOf(shown: Shown, k: number): Fc {
  const values = shown.raster.steps[k];
  const features: unknown[] = [];
  shown.raster.lattice.forEach((at, i) => {
    const c = colourOf(shown.scale, values[i]);
    if (!c) return;
    features.push({
      type: "Feature",
      properties: { value: values[i], colour: `rgb(${c[0]},${c[1]},${c[2]})` },
      geometry: { type: "Point", coordinates: at },
    });
  });
  return { type: "FeatureCollection", features };
}

/**
 * A column on each pixel of time `k` that has a value, in its colour. Heights in metres are the
 * values above the lowest one (a relief, a canopy as it stands); any other values are stretched so
 * the tallest column is a quarter of the layer's width.
 */
function columnsOf(shown: Shown, k: number): Fc {
  const { raster, blocks: bs, scale } = shown;
  const values = raster.steps[k];
  const [lo, hi] =
    scale.kind === "ramp" ? [scale.min, scale.max] : scale.kind === "classes" ? [Math.min(...scale.classes), Math.max(...scale.classes)] : [0, 0];
  const [w, s, e, n] = boundsOfRaster(raster);
  const across = (e - w) * 111_320 * Math.cos((((s + n) / 2) * Math.PI) / 180);
  const metres = shown.units === "m";
  const per = metres ? 1 : hi > lo ? across / 4 / (hi - lo) : 0;
  const features: unknown[] = [];
  for (let row = 0; row < raster.height; row++) {
    for (let col = 0; col < raster.width; col++) {
      const v = values[row * raster.width + col];
      const c = colourOf(scale, v);
      const ring = c && cellCorners(bs, col, row);
      if (!c || !ring) continue;
      features.push({
        type: "Feature",
        properties: { height: Math.max((v - lo) * per, 0.05), colour: `rgb(${c[0]},${c[1]},${c[2]})` },
        geometry: { type: "Polygon", coordinates: [[...ring, ring[0]]] },
      });
    }
  }
  return { type: "FeatureCollection", features };
}

/** What the corners clicked so far make: a polygon from three, a line from two, points from one. */
function drawnOf(kind: ShapeKind, points: number[][]): Drawn | undefined {
  const round = (p: number[]) => p.map((v) => Math.round(v * 1e6) / 1e6);
  // A double click also clicked twice: the same place is one corner.
  const pts = points.filter((p, i) => i === 0 || p[0] !== points[i - 1][0] || p[1] !== points[i - 1][1]).map(round);
  if (kind === "point") return pts.length === 1 ? { type: "Point", coordinates: pts[0] } : pts.length ? { type: "MultiPoint", coordinates: pts } : undefined;
  if (kind === "line") return pts.length < 2 ? undefined : { type: "LineString", coordinates: pts };
  return pts.length < 3 ? undefined : { type: "Polygon", coordinates: [[...pts, pts[0]]] };
}

/** The layers a click picks a shape on: areas, their edges and lines, and points. */
const PICKED = ["fields-fill", "fields", "fields-points"];

/** A few pixels around a point of the screen, so that a thin line or a dot is easy to hit. */
function around(p: { x: number; y: number }): [PointLike, PointLike] {
  return [
    [p.x - 4, p.y - 4],
    [p.x + 4, p.y + 4],
  ];
}
