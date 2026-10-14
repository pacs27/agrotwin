// The steps the engine suggests after a node (`POST /api/next`), for the inspector's next-step
// buttons and the menu a wire dropped on no node opens.

import { useEffect, useState } from "react";
import { api, type NextStep } from "../api";
import type { Graph } from "../graph";

/**
 * The steps the engine suggests after node `id` of the graph shown, best first: those the
 * examples, the folder's twins and the flows read after the same op. Empty while asking, and when
 * the engine cannot say.
 */
export function useSuggested(id: string, graph: Graph): NextStep[] {
  const [got, setGot] = useState<{ key: string; steps: NextStep[] }>({ key: "", steps: [] });
  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      api
        .next(graph, id)
        .then((steps) => live && setGot({ key: id, steps }))
        .catch(() => live && setGot({ key: id, steps: [] }));
    }, 150);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [id, graph]);
  return got.key === id ? got.steps : [];
}
