/** Markdown as a voice should read it: words only, without markup, code blocks or addresses. */
export function plain(markdown: string): string {
  return markdown
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/https?:\/\/(?:www\.)?([^\s/)>\]]+)[^\s)>\]]*/g, "$1")
    .replace(/^[ \t:|-]*-{3,}[ \t:|-]*$/gm, "")
    .replace(/^[ \t]*\|(.*?)\|?[ \t]*$/gm, (_, row: string) => row.split("|").map((x) => x.trim()).filter(Boolean).join(", "))
    .replace(/^[ \t]*(?:#{1,6}|>|[-*+])\s+/gm, "")
    .replace(/\*\*|__|~~|`/g, "")
    .replace(/(^|[^\p{L}\p{N}])[*_](\S(?:[^*_\n]*\S)?)[*_](?![\p{L}\p{N}])/gmu, "$1$2")
    .replace(/[ \t]+/g, " ")
    .replace(/\s*\n\s*/g, "\n")
    .trim();
}

/** Under the 4000 characters Android's text-to-speech takes at once. */
const longest = 3000;

/**
 * The next part of a reply to say, and where the one after it starts. A reply that is still being written is said up to
 * its last whole sentence. Code blocks are skipped.
 */
export function nextPart(text: string, from: number, done: boolean): { say: string; next: number } {
  let at = from;
  for (;;) {
    const rest = text.slice(at);
    const fence = /^[ \t]*```/m.exec(rest);
    if (fence && !rest.slice(0, fence.index).trim()) {
      const open = fence.index + fence[0].length;
      const close = /^[ \t]*```[ \t]*$/m.exec(rest.slice(open));
      if (!close) return { say: "", next: done ? text.length : at };
      at += open + close.index + close[0].length;
      continue;
    }
    let end = fence ? fence.index : rest.length;
    if (end > longest || (!fence && !done)) {
      const window = rest.slice(0, Math.min(end, longest));
      let cut = 0;
      for (const m of window.matchAll(/[.!?…:]["')\]*_]*\s|[。！？]|\n/g)) cut = m.index + m[0].length;
      if (!cut && end > longest) cut = window.lastIndexOf(" ") + 1 || longest;
      if (!cut) return { say: "", next: at };
      end = cut;
    }
    const say = plain(rest.slice(0, end));
    at += end;
    if (say || at >= text.length) return { say, next: at };
  }
}
