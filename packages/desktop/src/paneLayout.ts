export const modes = ["columns", "rows", "grid", "tabs"] as const;
export type Mode = (typeof modes)[number];
export interface Layout {
  panes: string[];
  hidden?: string[];
  splits?: Split[];
  active: string;
  mode: Mode;
  ratio: number;
  zoom: boolean;
}
export function restore(raw: unknown): Layout {
  const x = raw as Partial<Layout> | null;
  const panes = [
    ...new Set(
      Array.isArray(x?.panes)
        ? x.panes.filter((v): v is string => typeof v === "string" && (/^[\w-]+$/.test(v) || /^plugin:[^/\s]+\/[\w-]+$/.test(v)))
        : [],
    ),
  ];
  if (!panes.includes("main")) panes.unshift("main");
  const hidden = Array.isArray(x?.hidden)
    ? x.hidden.filter((k): k is string => typeof k === "string" && /^[\w-]+$/.test(k) && k !== "editor" && !panes.includes(k))
    : [];
  const splits: Split[] = [];
  const free = new Set(panes);
  for (const g of Array.isArray(x?.splits) ? x.splits : []) {
    if (!Array.isArray(g?.panes) || !["columns","rows","grid"].includes(g.mode)) continue;
    const members = g.panes.filter(k => free.delete(k));
    if (members.length > 1) splits.push({panes:members, mode:g.mode, ratio:Number.isFinite(g.ratio) ? Math.min(80,Math.max(20,g.ratio)) : 50});
  }
  return {
    panes,
    ...(splits.length ? {splits} : {}),
    ...(hidden.length ? { hidden: [...new Set(hidden)] } : {}),
    active: x?.active && panes.includes(x.active) ? x.active : "main",
    mode: x?.mode && modes.includes(x.mode) ? x.mode : "columns",
    ratio: typeof x?.ratio === "number" && Number.isFinite(x.ratio) ? Math.max(20, Math.min(80, x.ratio)) : 50,
    zoom: x?.zoom === true && panes.length > 1,
  };
}
export function removePane(layout: Layout, id: string): Layout {
  if (id === "main") return layout;
  const panes = layout.panes.filter((p) => p !== id);
  const sibling = windowLayout(layout).panes.find(k => k !== id);
  const splits = layout.splits?.map(g=>({...g,panes:g.panes.filter(k=>k!==id)})).filter(g=>g.panes.length>1);
  return { ...layout, panes, splits, active: layout.active === id ? (sibling ?? "main") : layout.active, zoom: false };
}
export function swap(layout: Layout, a: string, b: string): Layout {
  if (!layout.panes.includes(a) || !layout.panes.includes(b)) return layout;
  return { ...layout, panes: layout.panes.map((p) => (p === a ? b : p === b ? a : p)), active: a };
}
export function columns(l: Layout) {
  return l.mode === "rows" ? 1 : l.mode === "grid" ? Math.ceil(Math.sqrt(l.panes.length)) : l.panes.length;
}
export function neighbor(l: Layout, dir: string) {
  const i = l.panes.indexOf(l.active),
    n = columns(l);
  const delta = dir === "Left" ? -1 : dir === "Right" ? 1 : dir === "Up" ? -n : n;
  if ((dir === "Left" && i % n === 0) || (dir === "Right" && i % n === n - 1)) return l.active;
  // The final pane fills the remaining columns of a short grid row.
  if (dir === "Down" && (Math.floor(i / n) + 1) * n < l.panes.length) {
    return l.panes[Math.min(i + n, l.panes.length - 1)];
  }
  return l.panes[i + delta] ?? l.active;
}

// In tab mode a window can contain several panes. Unassigned panes are standalone windows.
export type Split = { panes: string[]; mode: "columns" | "rows" | "grid"; ratio: number };
export function windows(l: Layout): Split[] {
  const available = new Set(l.panes);
  const groups: Split[] = [];
  for (const pane of l.panes) {
    if (!available.has(pane)) continue;
    const split = l.splits?.find(s => s.panes.includes(pane));
    const panes = l.panes.filter(k => (k === pane || split?.panes.includes(k)) && available.delete(k));
    groups.push({panes, mode: split?.mode ?? "columns", ratio: split?.ratio ?? 50});
  }
  return groups;
}

export function windowLayout(l: Layout): Layout {
  if (l.mode !== "tabs") return l;
  const group = windows(l).find(g => g.panes.includes(l.active));
  return group && group.panes.length > 1 ? {...l, ...group} : {...l,panes:[l.active]};
}

export function placePane(l: Layout, key: string, mode?: "columns" | "rows"): Layout {
  if (l.active === key && mode) return l;
  const panes = [...new Set([...l.panes,key])];
  const groups = l.mode === "tabs" ? windows(l) : [{panes:l.panes,mode:l.mode,ratio:l.ratio}];
  const splits = groups.map(g => {
    const members = g.panes.filter(k => k !== key);
    if (mode && members.includes(l.active)) return {...g,mode,panes:[...members,key]};
    return {...g, panes:members};
  }).filter(g => g.panes.length > 1);
  return {...l,panes,active:key,mode:"tabs",splits,zoom:false,hidden:l.hidden?.filter(k=>k!==key)};
}
