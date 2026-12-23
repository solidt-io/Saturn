import type { Design } from "./index.ts";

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
  return { version: remote.version, html, css, strokes, purposes };
}

export async function resolveProposal(candidate: Design, live: Design, read: (version: number) => Promise<Design | null>) {
  if (candidate.version === live.version) return candidate;
  if (candidate.version > live.version) return;
  const original = candidate.version === 0 ? { version: 0, html: "", css: "", purposes: {}, strokes: [] } : await read(candidate.version);
  return original && original.version === candidate.version ? mergeDesign(original, candidate, live) : undefined;
}
