import { droppedThreads, threadDrag, threadLink } from "../threadLinks.ts";

export const REFERENCE_MIME = "application/x-saturn-ref";

export type ReferenceKind = "file" | "chat" | "subagent" | "pr" | "url" | "tool";

export interface DragReference {
  kind: ReferenceKind;
  label: string;
  value: string;
}

export function setReferenceDrag(dt: DataTransfer | null | undefined, ref: DragReference): void {
  if (!dt) return;
  try {
    dt.setData(REFERENCE_MIME, JSON.stringify(ref));
    dt.setData("text/plain", formatReferenceInsert(ref));
    dt.effectAllowed = "copyLink";
  } catch {}
}

export function formatReferenceInsert(ref: DragReference): string {
  switch (ref.kind) {
    case "file":
      return ref.value.startsWith("@") ? ref.value : `@${ref.value}`;
    case "chat":
    case "subagent":
      return ref.value.startsWith("saturn://thread/") ? ref.value : threadLink(ref.value);
    case "pr":
      return ref.value;
    case "tool":
      return ref.value.startsWith("$") ? ref.value : `$${ref.value}`;
    case "url":
      return ref.value;
  }
}

export function canAcceptChatDrop(dt: DataTransfer | null | undefined): boolean {
  if (!dt) return false;
  const types = Array.from(dt.types ?? []);
  return types.includes("Files") || types.includes(threadDrag) || types.includes(REFERENCE_MIME) || types.includes("text/uri-list");
}

export function readDroppedReference(dt: DataTransfer | null | undefined, targetSessionId?: string): { insert: string; label?: string } | null {
  if (!dt) return null;
  const rawRef = dt.getData(REFERENCE_MIME);
  if (rawRef) {
    try {
      const ref = JSON.parse(rawRef) as DragReference;
      if (ref && typeof ref.value === "string" && ref.value) {
        if ((ref.kind === "chat" || ref.kind === "subagent") && ref.value === targetSessionId) return null;
        return { insert: formatReferenceInsert(ref), label: ref.label };
      }
    } catch {}
  }
  const threads = droppedThreads(dt, targetSessionId);
  if (threads) return { insert: threads };
  const uri = dt.getData("text/uri-list")?.split(/\r?\n/).find((line) => line.trim() && !line.startsWith("#"))?.trim();
  if (uri && /^https?:\/\//i.test(uri)) return { insert: uri };
  return null;
}
