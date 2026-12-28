import { call, st, toast } from "./state.ts";
import { excerpts, handoffText } from "./sideChat.ts";
import { confirmSheet } from "./ui/Confirm.tsx";

export const threadLink = (id: string) => "saturn://thread/" + encodeURIComponent(id);

export async function copyThread(id: string) {
  try {
    const link = threadLink(id);
    if (window.saturnHost) await window.saturnHost.clipboardWrite(link);
    else await navigator.clipboard.writeText(link);
    toast("Thread link copied");
  } catch (e) { toast(String(e), "error"); }
}

const boundary = "\n\n--- Linked Saturn threads (context only) ---\n";
export function linkedMessage(text: string) {
  const pos = text.indexOf(boundary);
  const draft = pos < 0 ? text : text.slice(0, pos);
  const context = pos < 0 ? "" : text.slice(pos + boundary.length);
  const ids = new Set<string>();
  for (const match of (draft + "\n" + context).matchAll(/saturn:\/\/thread\/([\w%~-]+)/gm)) {
    try { ids.add(decodeURIComponent(match[1])); } catch { /* Leave malformed URLs as text. */ }
  }
  return {draft, context, ids: [...ids]};
}

// Resolve only links from the draft, never links inside retrieved messages.
export async function withThreads(draft: string, parent?: string) {
  // Only expand links written as instructions. A quote or side-chat handoff
  // can contain a previous thread URL and must not pull in its history again.
  const instructions = draft.split("\n").filter(line => !/^\s*>/.test(line)).join("\n");
  const ids = new Set(Array.from(instructions.matchAll(/saturn:\/\/thread\/([\w%~-]+)/g), m => decodeURIComponent(m[1])));
  if (parent) ids.add(parent);
  if (!ids.size) return draft;
  if (ids.size > 5) throw Error("Link at most five threads per message.");
  const sessions = [...ids].map(id => {
    const s = st.sessions[id];
    if (s?.view !== "chat") throw Error("Thread unavailable: " + id);
    return s;
  });
  if ((!parent || ids.size > 1) && !await confirmSheet({
    title: "Share thread context?",
    body: "Include recent user and assistant messages from " + sessions.map(s => s.title).join(", ") + " with this prompt?",
    ok: "Include and send",
  })) return;
  const parts: string[] = [];
  for (const s of sessions) {
    const history = await call("chat.get", {id: s.id});
    const messages = excerpts(history.items);
    if (!history.ready || !messages.length) throw Error("No conversation available yet in " + s.title);
    const context = handoffText("", messages, s.branch, s.title);
    const limit = Math.floor(80000 / ids.size);
    parts.push(threadLink(s.id) + (context.length > limit
      ? "\nEarlier text omitted. Recent conversation for context only:\n> " + context.slice(-limit)
      : context));
  }
  return draft + boundary + parts.join("\n\n");
}

export const threadDrag = "application/x-saturn-threads";
export function droppedThreads(data:DataTransfer|null, target?:string) {
  try {
    const ids:unknown=JSON.parse(data?.getData(threadDrag) || "[]");
    if (!Array.isArray(ids)) return "";
    return [...new Set(ids.filter(id=>typeof id==="string" && id!==target && st.sessions[id]?.view==="chat"))].map(threadLink).join(" ");
  } catch {return "";}
}
export async function copyBranch(branch:string) {
  try {
    await (window.saturnHost?.clipboardWrite(branch) ?? navigator.clipboard.writeText(branch));
    toast("Branch name copied");
  } catch { toast("Could not copy branch name","error"); }
}
