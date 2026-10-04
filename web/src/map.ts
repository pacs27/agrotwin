// The map: a layer's values as the engine wrote them (GeoJSON, one point per cell centre in
// WGS 84, one file per time), the shapes of the graph (their geometry is the engine's, in their
// specs), and drawing a new one.

import { LngLatBounds, Map as MapLibre, NavigationControl, setWorkerUrl, type GeoJSONSource } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import worker from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import type { Geometry, Spec } from "./api";
import { timeOf } from "./api";
import { RAMP, rampStops, SHAPE_COLOR } from "./colors";
import { boundsOf } from "./shapes";
import { metres, radiusAtZoom0, valuesOf, type Fc } from "./values";
import type { Graph } from "./graph";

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

export class ResultMap {
  readonly map: MapLibre;
  private times: { time?: string; data: Fc }[] = [];
  private legend: HTMLElement;
  private slider: HTMLInputElement;
  private clock: HTMLElement;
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
      this.map.addSource("values", { type: "geojson", data: EMPTY });
      this.map.addSource("draft", { type: "geojson", data: EMPTY });
      this.map.addLayer({ id: "values", type: "circle", source: "values", paint: { "circle-opacity": 0.85 } });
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
    this.map.on("mousemove", "fields-fill", () => {
      if (!this.drawing) this.map.getCanvas().style.cursor = "pointer";
    });
    this.map.on("mouseleave", "fields-fill", () => {
      if (!this.drawing) this.map.getCanvas().style.cursor = "";
    });
    this.map.on("dblclick", (e) => {
      if (!this.drawing) return;
      e.preventDefault();
      this.finish();
    });

    const bar = document.createElement("div");
    bar.className = "map-bar";
    bar.innerHTML = `<select class="base"><option value="satellite">Satellite</option><option value="streets">Streets</option></select>
      <span class="clock"></span><input class="time" type="range" min="0" max="0" value="0" hidden />
      <div class="legend"></div>`;
    root.append(bar);
    bar.querySelector<HTMLSelectElement>(".base")!.onchange = (e) => {
      const base = (e.target as HTMLSelectElement).value;
      for (const k of Object.keys(BASES)) this.map.setLayoutProperty(k, "visibility", k === base ? "visible" : "none");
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

  /** The files of a layer, one per time, on one colour scale. */
  async show(layer: string, files: string[], spec: Spec | undefined): Promise<void> {
    await this.ready();
    const data = await Promise.all(files.map((f) => fetch(f).then((r) => r.json() as Promise<Fc>)));
    this.times = files.map((f, i) => ({ time: timeOf(f), data: data[i] }));
    const all = data.flatMap((fc) => valuesOf(fc, layer));
    const min = all.length ? Math.min(...all) : 0;
    const max = all.length ? Math.max(...all) : 1;
    const bounds = new LngLatBounds();
    for (const fc of data) for (const f of fc.features) bounds.extend(f.geometry.coordinates as [number, number]);
    const lat = bounds.isEmpty() ? 0 : bounds.getCenter().lat;
    const r0 = radiusAtZoom0(metres(spec?.resolution, lat), lat);
    this.map.setPaintProperty("values", "circle-radius", ["interpolate", ["exponential", 2], ["zoom"], 0, r0, 24, r0 * 2 ** 24]);
    this.map.setPaintProperty("values", "circle-color", [
      "case",
      ["==", ["typeof", ["get", layer]], "number"],
      ["interpolate", ["linear"], ["get", layer], ...rampStops(min, max)],
      "rgba(0,0,0,0)",
    ]);
    const units = spec?.units && spec.units !== "1" ? ` ${spec.units}` : "";
    const fmt = (v: number) => (Math.abs(v) >= 100 ? v.toFixed(0) : v.toPrecision(3));
    this.legend.innerHTML = all.length
      ? `<b>${layer}</b> <span>${fmt(min)}</span><i style="background:linear-gradient(90deg,${RAMP.join(",")})"></i><span>${fmt(max)}${units}</span>`
      : `<b>${layer}</b> <span>no values: every cell is nodata</span>`;
    this.slider.max = String(Math.max(0, this.times.length - 1));
    this.slider.hidden = this.times.length < 2;
    this.slider.value = this.slider.max;
    this.showTime(this.times.length - 1);
    if (!bounds.isEmpty()) this.map.fitBounds(bounds, { padding: 60, maxZoom: 18, duration: 600 });
  }

  private showTime(i: number): void {
    const t = this.times[i];
    this.source("values").setData((t?.data ?? EMPTY) as never);
    this.clock.textContent = t?.time ? `${t.time.slice(0, 16).replace("T", " ")} (${i + 1}/${this.times.length})` : "";
  }

  clear(): void {
    this.times = [];
    this.legend.innerHTML = "";
    this.clock.textContent = "";
    this.slider.hidden = true;
    if (this.map.getSource("values")) this.source("values").setData(EMPTY as never);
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
