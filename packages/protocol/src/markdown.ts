/** What agents write, parsed once for the desktop and the mobile app, which each draw it their own way. */
export type Block =
  | { t: "code"; lang: string; text: string }
  | { t: "h"; level: number; text: string }
  | { t: "list"; ordered: boolean; items: string[] }
  | { t: "quote"; text: string }
  | { t: "table"; head: string[]; rows: string[][] }
  | { t: "hr" }
  | { t: "p"; text: string };

export type Span =
  | { t: "text"; text: string }
  | { t: "code"; text: string }
  | { t: "strong"; kids: Span[] }
  | { t: "em"; kids: Span[] }
  | { t: "link"; href: string; kids: Span[] }
  /** An image file on the agent's machine. */
  | { t: "image"; path: string; alt: string };

const cells = (line: string): string[] =>
  line
    .trim()
    .replace(/^\||\|$/g, "")
    .split("|")
    .map((c) => c.trim());

/** Covers what agents write: fences, headings, flat lists, quotes, tables. An unclosed fence while streaming still renders as code. */
export function blocks(src: string): Block[] {
  const lines = src.replace(/\r\n/g, "\n").split("\n");
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fence = /^\s*(```+|~~~+)\s*([\w+-]*)/.exec(line);
    if (fence) {
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith(fence[1])) body.push(lines[i++]);
      i++;
      out.push({ t: "code", lang: fence[2], text: body.join("\n") });
      continue;
    }
    if (!line.trim()) {
      i++;
      continue;
    }
    const h = /^(#{1,6})\s+(.*)$/.exec(line);
    if (h) {
      out.push({ t: "h", level: h[1].length, text: h[2] });
      i++;
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
      out.push({ t: "hr" });
      i++;
      continue;
    }
    if (line.trim().startsWith("|") && i + 1 < lines.length && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1])) {
      const head = cells(line);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && lines[i].trim().startsWith("|")) rows.push(cells(lines[i++]));
      out.push({ t: "table", head, rows });
      continue;
    }
    const item = /^\s*([-*+]|\d+[.)])\s+/;
    if (item.test(line)) {
      const ordered = /^\s*\d/.test(line);
      const items: string[] = [];
      while (i < lines.length && (item.test(lines[i]) || (/^\s{2,}\S/.test(lines[i]) && items.length))) {
        if (item.test(lines[i])) items.push(lines[i].replace(item, ""));
        else items[items.length - 1] += " " + lines[i].trim();
        i++;
      }
      out.push({ t: "list", ordered, items });
      continue;
    }
    if (line.startsWith(">")) {
      const body: string[] = [];
      while (i < lines.length && lines[i].startsWith(">")) body.push(lines[i++].replace(/^>\s?/, ""));
      out.push({ t: "quote", text: body.join("\n") });
      continue;
    }
    const body: string[] = [];
    while (i < lines.length && lines[i].trim() && !/^(#{1,6}\s|\s*```|\s*~~~|>|\s*([-*+]|\d+[.)])\s)/.test(lines[i])) body.push(lines[i++]);
    if (!body.length) body.push(lines[i++]);
    out.push({ t: "p", text: body.join("\n") });
  }
  return out;
}

/** A web image becomes a link: loading it by itself would tell its server what the chat holds. */
function image(alt: string, src: string): Span {
  if (/^https?:/i.test(src)) return { t: "link", href: src, kids: [{ t: "text", text: alt || src }] };
  if (/^data:/i.test(src)) return { t: "text", text: alt || "image" };
  let path = src.replace(/^file:\/\//i, "");
  try {
    path = decodeURI(path);
  } catch {}
  return { t: "image", path, alt };
}

const INLINE = /(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)|!\[([^\]\n]*)\]\((?:<([^>\n]+)>|((?:[^()\n]|\([^()\n]*\))+?))(?:\s+"[^"\n]*")?\)|\*\*([^*]+)\*\*|__([^_]+)__|\[([^\]]+)\]\(([^)\s]+)\)|(?<![\w*])\*(?!\s)([^*\n]+?)\*(?!\w)|(?<!\w)_(?!\s)([^_\n]+?)_(?!\w)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

export function spans(text: string): Span[] {
  const out: Span[] = [];
  let last = 0;
  for (const m of text.matchAll(INLINE)) {
    if (m.index > last) out.push({ t: "text", text: text.slice(last, m.index) });
    if (m[1]) out.push({ t: "code", text: m[2] });
    else if (m[4] || m[5]) out.push(image(m[3], (m[4] ?? m[5]).trim()));
    else if (m[6] || m[7]) out.push({ t: "strong", kids: spans(m[6] ?? m[7]) });
    else if (m[8]) out.push({ t: "link", href: m[9], kids: spans(m[8]) });
    else if (m[10] || m[11]) out.push({ t: "em", kids: spans(m[10] ?? m[11]) });
    else if (m[12]) out.push({ t: "link", href: m[12], kids: [{ t: "text", text: m[12] }] });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ t: "text", text: text.slice(last) });
  return out;
}
