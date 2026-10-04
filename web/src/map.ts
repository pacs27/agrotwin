// The map: a layer's values as the engine computed them (its own pixels, one image per block of
// the grid, pinned where the engine says; the value under the pointer is read from those same
// pixels), the shapes of the graph (their geometry is the engine's, in their specs), and drawing
// a new one.

import { LngLatBounds, Map as MapLibre, NavigationControl, setWorkerUrl, type GeoJSONSource, type ImageSource } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import worker from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import type { Geometry, Spec } from "./api";
import { SHAPE_COLOR } from "./colors";
import { esc } from "./html";
import {
  blocks,
  boundsOfRaster,
  cellAt,
  cellCorners,
  legendHtml,
  paint,
  scaleOf,
  valueText,
  type Block,
  type Raster,
  type Scale,
} from "./raster";
import { boundsOf } from "./shapes";
import type { Graph } from "./graph";

type Fc = { type: "FeatureCollection"; features: unknown[] };

type Polygon = { type: "Polygon"; coordinates: number[][][] };

// MapLibre's worker, bundled by Vite next to the page.
setWorkerUrl(worker);

const EMPTY: Fc = { type: "FeatureCollection", features: [] };

const BASES = {
  satellite: {
    tiles: ["https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}"],
    attribution: "Imagery © Esri, Maxar, Earthstar Geographics",
  },
  streets: {
    tiles: ["https://tile.openstreetmap.org/{z}/{x}/{y}.png"],
    attribution: "© OpenStreetMap contributors",
  },
};

/** What a layer on show is: its pixels, how they are coloured, and what to call them. */
interface Shown {
  layer: string;
  units: string;
  raster: Raster;
  blocks: Block[];
  scale: Scale;
  time: number;
}

export class ResultMap {
  readonly map: MapLibre;
  private shown: Shown | undefined;
  private sources: string[] = [];
  private opacity = 0.85;
  private legend: HTMLElement;
  private slider: HTMLInputElement;
  private clock: HTMLElement;
  private probe: HTMLElement;
  private styled: Promise<void>;
  private drawing: { points: number[][]; done: (p: Polygon | undefined) => void } | undefined;
  private shapes = new Map<string, Geometry>();

  /** `pick(id)` is called when a shape is clicked on the map. */
  constructor(root: HTMLElement, pick: (id: string) => void = () => {}) {
    const el = document.createElement("div");
    el.className = "map";
    root.append(el);
    this.map = new MapLibre({
      container: el,
      style: {
        version: 8,
        sources: Object.fromEntries(
          Object.entries(BASES).map(([k, b]) => [k, { type: "raster", tileSize: 256, maxzoom: 19, ...b }]),
        ),
        layers: [
          { id: "satellite", type: "raster", source: "satellite" },
          { id: "streets", type: "raster", source: "streets", layout: { visibility: "none" } },
        ],
      },
      center: [-4.8, 37.9],
      zoom: 5,
      attributionControl: { compact: true },
    });
    this.map.addControl(new NavigationControl({ showCompass: false }), "top-right");
    let styled = () => {};
    this.styled = new Promise((r) => (styled = r));
    // The style is inline, so its sources can be added before the first tiles arrive.
    this.map.once("style.load", () => {
      this.map.addSource("fields", { type: "geojson", data: EMPTY });
      this.map.addSource("cell", { type: "geojson", data: EMPTY });
      this.map.addSource("draft", { type: "geojson", data: EMPTY });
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
      styled();
    });
    this.map.on("click", (e) => {
      if (this.drawing) {
        this.drawing.points.push([e.lngLat.lng, e.lngLat.lat]);
        return this.drawDraft();
      }
      const hit = this.map.queryRenderedFeatures(e.point, { layers: ["fields-fill"] })[0];
      const id = hit?.properties?.id;
      if (typeof id === "string" && id) pick(id);
    });
    this.map.on("mousemove", (e) => {
      if (this.drawing) return;
      const onShape = this.map.queryRenderedFeatures(e.point, { layers: ["fields-fill"] }).length > 0;
      this.map.getCanvas().style.cursor = onShape ? "pointer" : "";
      this.hover([e.lngLat.lng, e.lngLat.lat], e.point);
    });
    this.map.getCanvas().addEventListener("mouseleave", () => this.hover(undefined));
    this.map.on("dblclick", (e) => {
      if (!this.drawing) return;
      e.preventDefault();
      this.finish();
    });

    this.probe = document.createElement("div");
    this.probe.className = "probe";
    this.probe.hidden = true;
    root.append(this.probe);

    const bar = document.createElement("div");
    bar.className = "map-bar";
    bar.innerHTML = `<select class="base"><option value="satellite">Satellite</option><option value="streets">Streets</option></select>
      <label class="opacity" hidden title="How much of the map under the values shows through">Opacity <input type="range" min="0" max="100" value="85" /></label>
      <span class="clock"></span><input class="time" type="range" min="0" max="0" value="0" hidden />
      <div class="legend"></div>`;
    root.append(bar);
    bar.querySelector<HTMLSelectElement>(".base")!.onchange = (e) => {
      const base = (e.target as HTMLSelectElement).value;
      for (const k of Object.keys(BASES)) this.map.setLayoutProperty(k, "visibility", k === base ? "visible" : "none");
    };
    const opacity = bar.querySelector<HTMLInputElement>(".opacity input")!;
    opacity.oninput = () => {
      this.opacity = Number(opacity.value) / 100;
      for (const id of this.sources) this.map.setPaintProperty(id, "raster-opacity", this.opacity);
    };
    this.legend = bar.querySelector(".legend")!;
    this.clock = bar.querySelector(".clock")!;
    this.slider = bar.querySelector(".time")!;
    this.slider.oninput = () => this.showTime(Number(this.slider.value));
    document.addEventListener("keydown", (e) => {
      if (!this.drawing) return;
      if (e.key === "Enter") this.finish();
      if (e.key === "Escape") this.finish(true);
    });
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
    this.shapes = new Map(
      Object.entries(specs).flatMap(([id, s]) => (s.kind === "shape" && s.shape ? [[id, s.shape] as const] : [])),
    );
    const drawn = [...this.shapes].map(([id, geometry]) => ({ id, geometry }));
    for (const n of graph.nodes) {
      const b = n.params?.boundary as { type?: string; geometry?: unknown } | undefined;
      if (b && typeof b === "object") drawn.push({ id: n.id, geometry: (b.type === "Feature" ? b.geometry : b) as Geometry });
    }
    const features = drawn.map(({ id, geometry }) => ({
      type: "Feature",
      properties: { id, selected: id === selected },
      geometry,
    }));
    this.source("fields").setData({ type: "FeatureCollection", features } as never);
    return features.length > 0;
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

  /** A layer's pixels, every time on one colour scale, its latest time on show. */
  async show(layer: string, raster: Raster, spec: Spec | undefined): Promise<void> {
    await this.ready();
    this.clear();
    const shown: Shown = {
      layer,
      units: spec?.units && spec.units !== "1" ? spec.units : "",
      raster,
      blocks: blocks(raster),
      scale: scaleOf(raster.steps),
      time: raster.steps.length - 1,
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
          paint: { "raster-resampling": "nearest", "raster-fade-duration": 0, "raster-opacity": this.opacity },
        },
        "fields-fill",
      );
      this.sources.push(id);
    });
    this.legend.innerHTML = legendHtml(layer, shown.scale, shown.units);
    this.legend.parentElement!.querySelector<HTMLElement>(".opacity")!.hidden = false;
    this.slider.max = String(Math.max(0, raster.steps.length - 1));
    this.slider.hidden = raster.steps.length < 2;
    this.slider.value = this.slider.max;
    this.showTime(shown.time);
    const [w, s, e, n] = boundsOfRaster(raster);
    this.map.fitBounds([w, s, e, n], { padding: 60, maxZoom: 18, duration: 600 });
  }

  private showTime(k: number): void {
    const shown = this.shown;
    if (!shown) return;
    shown.time = k;
    shown.blocks.forEach((b, i) => {
      const image = new ImageData(paint(shown.raster, k, b, shown.scale), b.width, b.height);
      (this.map.getSource(`values-${i}`) as ImageSource | undefined)?.updateImage({ image });
    });
    const t = shown.raster.times[k];
    const n = shown.raster.steps.length;
    this.clock.textContent = t ? `${t.slice(0, 16).replace("T", " ")}${n > 1 ? ` (${k + 1}/${n})` : ""}` : "";
    this.probe.hidden = true;
  }

  /** Outlines the pixel under the pointer and says its value; `undefined` when the pointer left. */
  private hover(at: [number, number] | undefined, point?: { x: number; y: number }): void {
    const shown = this.shown;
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
    this.probe.innerHTML = `<b>${esc(valueText(v))}</b>${units}<small>${esc(shown.layer)}${esc(when)}</small>`;
    this.probe.classList.toggle("nodata", !Number.isFinite(v));
    this.probe.style.transform = `translate(${point.x + 14}px, ${point.y + 14}px)`;
    this.probe.hidden = false;
  }

  clear(): void {
    this.shown = undefined;
    for (const id of this.sources) {
      if (this.map.getLayer(id)) this.map.removeLayer(id);
      if (this.map.getSource(id)) this.map.removeSource(id);
    }
    this.sources = [];
    this.legend.innerHTML = "";
    this.legend.parentElement!.querySelector<HTMLElement>(".opacity")!.hidden = true;
    this.clock.textContent = "";
    this.slider.hidden = true;
    this.hover(undefined);
  }

  /** A polygon clicked on the map: Enter or a double click ends it, Escape drops it. */
  draw(): Promise<Polygon | undefined> {
    this.finish(true);
    this.map.doubleClickZoom.disable();
    this.map.getCanvas().style.cursor = "crosshair";
    return new Promise((done) => (this.drawing = { points: [], done }));
  }

  private finish(cancel = false): void {
    const d = this.drawing;
    if (!d) return;
    this.drawing = undefined;
    this.map.getCanvas().style.cursor = "";
    this.source("draft").setData(EMPTY as never);
    setTimeout(() => this.map.doubleClickZoom.enable(), 0);
    // A double click also clicked twice: the same place is one vertex.
    const pts = d.points.filter((p, i) => i === 0 || p[0] !== d.points[i - 1][0] || p[1] !== d.points[i - 1][1]);
    const round = (p: number[]) => p.map((v) => Math.round(v * 1e6) / 1e6);
    d.done(cancel || pts.length < 3 ? undefined : { type: "Polygon", coordinates: [[...pts, pts[0]].map(round)] });
  }

  private drawDraft(): void {
    const pts = this.drawing!.points;
    this.source("draft").setData({
      type: "FeatureCollection",
      features: [
        { type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: pts.length > 2 ? [...pts, pts[0]] : pts } },
        ...pts.map((p) => ({ type: "Feature", properties: {}, geometry: { type: "Point", coordinates: p } })),
      ],
    } as never);
  }
}
