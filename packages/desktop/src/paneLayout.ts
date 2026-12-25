export const modes = ["columns", "rows", "grid", "tabs"] as const;
export type Mode = (typeof modes)[number];
export interface Layout {
  panes: string[];
  hidden?: string[];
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
  return {
    panes,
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
  return { ...layout, panes, active: layout.active === id ? "main" : layout.active, zoom: false };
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
