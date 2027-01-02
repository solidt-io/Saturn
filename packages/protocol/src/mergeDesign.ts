import type { Design, DesignComponent } from "./index.ts";

// Merge independent edits. Both pens may append, but never guess which stroke
// an undo was meant to remove if the saved drawing has changed underneath it.
export function mergeDesign(base: Design, draft: Design, remote: Design): Design | undefined {
  let conflict = false;
  function field<T>(before: T, local: T, saved: T) {
    if (local === before) return saved;
    if (saved !== before && saved !== local) conflict = true;
    return local;
  }
  const html = field(base.html, draft.html, remote.html);
  const css = field(base.css, draft.css, remote.css);
  const keys = new Set([base, draft, remote].flatMap((d) => Object.keys(d.purposes)));
  const get = (d: Design, k: string) => (Object.hasOwn(d.purposes, k) ? d.purposes[k] : undefined);
  const purposes = Object.fromEntries(
    [...keys].flatMap((k) => {
      const value = field(get(base, k), get(draft, k), get(remote, k));
      return value === undefined ? [] : [[k, value]];
    }),
  );
  if (conflict) return;
  const original = JSON.stringify(base.strokes);
  const appended = (d: Design) => JSON.stringify(d.strokes.slice(0, base.strokes.length)) === original;
  let strokes = remote.strokes;
  if (JSON.stringify(draft.strokes) !== original && JSON.stringify(draft.strokes) !== JSON.stringify(remote.strokes)) {
    if (JSON.stringify(remote.strokes) === original) strokes = draft.strokes;
    else if (appended(draft) && appended(remote)) strokes = [...remote.strokes, ...draft.strokes.slice(base.strokes.length)];
    else return;
  }
  const hasComponents = (d: Design) => Object.hasOwn(d, "components");
  const baseComponents = base.components ?? [];
  const localComponents = draft.components ?? baseComponents;
  const remoteComponents = remote.components ?? baseComponents;
  const components = mergeComponents(baseComponents, localComponents, remoteComponents);
  if (components === undefined) return;
  const merged: Design = { version: remote.version, html, css, strokes, purposes };
  if (hasComponents(base) || hasComponents(draft) || hasComponents(remote)) merged.components = components;
  return merged;
}

/** Merge independent component edits while keeping concurrent layout changes reviewable. */
function mergeComponents(
  base: DesignComponent[],
  local: DesignComponent[],
  remote: DesignComponent[],
): DesignComponent[] | undefined {
  const same = (a: DesignComponent[], b: DesignComponent[]) => JSON.stringify(a) === JSON.stringify(b);
  if ([base, local, remote].some((items) => new Set(items.map((component) => component.id)).size !== items.length)) return;
  if (same(local, base) || same(local, remote)) return remote;
  if (same(remote, base)) return local;

  const byId = (items: DesignComponent[]) => new Map(items.map((component) => [component.id, component]));
  const baseById = byId(base);
  const localById = byId(local);
  const remoteById = byId(remote);
  const ids = new Set([...baseById.keys(), ...localById.keys(), ...remoteById.keys()]);
  const merged = new Map<string, DesignComponent | undefined>();
  for (const id of ids) {
    const before = baseById.get(id);
    const draft = localById.get(id);
    const saved = remoteById.get(id);
    if (sameComponent(draft, before)) merged.set(id, saved);
    else if (sameComponent(saved, before) || sameComponent(saved, draft)) merged.set(id, draft);
    else return;
  }

  const baseIds = base.map((component) => component.id);
  const baseIdSet = new Set(baseIds);
  const localBaseOrder = local.map((component) => component.id).filter((id) => baseIdSet.has(id));
  const remoteBaseOrder = remote.map((component) => component.id).filter((id) => baseIdSet.has(id));
  const sameIds = (a: string[], b: string[]) => a.length === b.length && a.every((id, index) => id === b[index]);
  const localOrderChanged = !sameIds(localBaseOrder, baseIds);
  const remoteOrderChanged = !sameIds(remoteBaseOrder, baseIds);
  if (localOrderChanged && remoteOrderChanged && !sameIds(localBaseOrder, remoteBaseOrder)) return;
  const preferLocal = localOrderChanged && (!remoteOrderChanged || sameIds(localBaseOrder, remoteBaseOrder));
  const preferred = preferLocal ? local : remote;
  const secondary = preferLocal ? remote : local;
  const ordered: DesignComponent[] = [];
  const seen = new Set<string>();
  for (const component of [...preferred, ...secondary]) {
    if (seen.has(component.id)) continue;
    const value = merged.get(component.id);
    if (value === undefined) continue;
    ordered.push(value);
    seen.add(component.id);
  }
  return ordered;
}

function sameComponent(a: DesignComponent | undefined, b: DesignComponent | undefined) {
  return a === b || (a !== undefined && b !== undefined && JSON.stringify(a) === JSON.stringify(b));
}

export async function resolveProposal(candidate: Design, live: Design, read: (version: number) => Promise<Design | null>) {
  if (candidate.version === live.version) return candidate;
  if (candidate.version > live.version) return;
  const original = candidate.version === 0 ? { version: 0, html: "", css: "", purposes: {}, strokes: [] } : await read(candidate.version);
  return original && original.version === candidate.version ? mergeDesign(original, candidate, live) : undefined;
}
