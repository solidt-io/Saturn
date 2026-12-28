import { createSignal } from "solid-js";
import { placePane, restore, type Layout } from "./paneLayout.ts";
import { machineOf, st } from "./state.ts";

const storage = "saturn.workspace.v1";
function load(): Record<string, Layout> {
  try {
    return Object.fromEntries(Object.entries(JSON.parse(localStorage.getItem(storage) ?? "{}")).map(([id, l]) => [id, restore(l)]));
  } catch {
    return {};
  }
}
const [layouts, setLayouts] = createSignal(load());
const initial = restore(null);
export function layout(id = st.active): Layout {
  return id ? (layouts()[id] ?? initial) : initial;
}
export function store(id: string, l: Layout) {
  setLayouts((prev) => ({ ...prev, [id]: l }));
  try {
    localStorage.setItem(storage, JSON.stringify(layouts()));
  } catch {}
}

export function compatible(root: string, id: string) {
  const parent = st.sessions[root],
    child = st.sessions[id];
  return (
    root !== id &&
    !!parent &&
    !!child &&
    !child.archived &&
    !parent.archived &&
    child.projectId === parent.projectId &&
    machineOf(id) === machineOf(root)
  );
}

export function members(root: string) {
  const l = layout(root);
  return [...l.panes, ...(l.hidden ?? [])].filter((id) => compatible(root, id));
}

export function ownerOf(id: string) {
  return Object.keys(layouts()).find((key) => {
    const l = layouts()[key];
    return (l.panes.includes(id) || l.hidden?.includes(id)) && compatible(key, id);
  });
}

export function reveal(root: string, id: string, tab = false) {
  const l = layout(root);
  if (tab) return store(root, placePane(l,id));
  store(root, {
    ...l,
    panes: [...new Set([...l.panes, id])],
    hidden: l.hidden?.filter((k) => k !== id),
    active: id,
    mode: l.mode,
    zoom: false,
  });
}
