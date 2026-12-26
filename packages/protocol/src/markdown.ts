/** What agents write, parsed once for the desktop and the mobile app, which each draw it their own way. */
export type Block =
  | { t:"details"; title:string; open:boolean; children:Block[] }
  | { t: "math"; text: string }
  | { t: "code"; lang: string; text: string; meta?:string; incomplete?:true }
  | { t: "h"; level: number; text: string }
  | { t: "list"; ordered: boolean; items: string[] }
  | { t: "quote"; text: string }
  | { t: "table"; head: string[]; rows: string[][] }
  | { t: "hr" }
  | { t: "p"; text: string };

export type Span =
  | { t: "math"; text: string }
  | { t: "text"; text: string }
  | { t: "code"; text: string }
  | { t: "strong"; kids: Span[] }
  | { t: "em"; kids: Span[] }
  | { t: "link"; href: string; kids: Span[] }
  /** An image file on the agent's machine. */
  | { t: "image"; path: string; alt: string };

// Keep delimiters for clients that show source and for incomplete/invalid TeX.
// Single dollars must hug the expression so "$5 and $10" stays ordinary text.
const MATH = /(?<!\\)(?:\$\$.+?\$\$|\\\(.+?\\\)|\\\[.+?\\\]|(?<!\$)\$(?![\s$])(?:\\.|[^\\$\n])+(?<!\s)\$(?![\d$]))/;
const CELL_TOKEN = new RegExp(MATH.source + String.raw`|\|`, "g");

function cells(line: string): string[] {
  const row = line.trim().replace(/^\||\|$/g, "");
  const result: string[] = [];
  let start = 0;
  for (const token of row.matchAll(CELL_TOKEN)) {
    if (token[0] !== "|") continue;
    result.push(row.slice(start, token.index).trim());
    start = token.index + 1;
  }
  result.push(row.slice(start).trim());
  return result;
}

const DISPLAY = /^\s*(\$\$|\\\[)\s*$/;

/** Covers what agents write: fences, headings, flat lists, quotes, tables. An unclosed fence while streaming still renders as code. */
export function blocks(src: string): Block[] {
  const lines = src.replace(/\r\n/g, "\n").split("\n");
  const root: Block[] = [];
  let out=root;
  const stack:Block[][]=[];

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const details=/^\s*<details(\s+open)?>\s*(?:<summary>(.*?)<\/summary>)?\s*$/i.exec(line);
    if(details && stack.length<20){
      i++;
      const summary=details[2]===undefined && /^\s*<summary>(.*?)<\/summary>\s*$/i.exec(lines[i]??"");
      if(summary)i++;
      const children:Block[]=[];
      const title=details[2] || (summary && summary[1]) || "Details";
      out.push({t:"details",title,open:!!details[1],children});
      stack.push(out);
      out=children;
      continue;
    }
    if(stack.length && /^\s*<\/details>\s*$/i.test(line)){
      out=stack.pop()!;
      i++;
      continue;
    }
    const fence = /^\s*(```+|~~~+)\s*([\w+-]*)/.exec(line);
    if (fence) {
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith(fence[1])) body.push(lines[i++]);
      const meta=line.slice(fence[0].length).trim();
      const incomplete=i>=lines.length;
      i++;
      out.push({ t: "code", lang: fence[2], text: body.join("\n"), ...(meta?{meta}:{}), ...(incomplete?{incomplete:true as const}:{}) });
      continue;
    }
    if (!line.trim()) {
      i++;
      continue;
    }
    const display = DISPLAY.exec(line);
    if (display) {
      const close = display[1] === "$$" ? "$$" : "\\]";
      let end = i + 1;
      while (end < lines.length && lines[end].trim() !== close && !/^\s*(```|~~~)/.test(lines[end])) end++;
      if (lines[end]?.trim() === close) {
        out.push({ t: "math", text: lines.slice(i, end + 1).join("\n").trim() });
        i = end + 1;
        continue;
      }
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
    while (i < lines.length && lines[i].trim() && !/^\s*<\/?details\b/i.test(lines[i]) && !DISPLAY.test(lines[i]) && !/^(#{1,6}\s|\s*```|\s*~~~|>|\s*([-*+]|\d+[.)])\s)/.test(lines[i])) body.push(lines[i++]);
    if (!body.length) body.push(lines[i++]);
    out.push({ t: "p", text: body.join("\n") });
  }
  return root;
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

const MARKUP = /(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)|!\[([^\]\n]*)\]\((?:<([^>\n]+)>|((?:[^()\n]|\([^()\n]*\))+?))(?:\s+"[^"\n]*")?\)|\*\*([^*]+)\*\*|__([^_]+)__|\[([^\]]+)\]\(([^)\s]+)\)|(?<![\w*])\*(?!\s)([^*\n]+?)\*(?!\w)|(?<!\w)_(?!\s)([^_\n]+?)_(?!\w)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

const INLINE = new RegExp(MARKUP.source + "|(" + MATH.source + ")", "g");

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
    else if (m[13]) out.push({ t: "math", text: m[0] });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ t: "text", text: text.slice(last) });
  return out;
}

/** Ranges the clipboard serializer needs to escape literal math markers. */
export function markdownMathRanges(text:string) {
  return Array.from(text.matchAll(new RegExp(MATH.source,"g")),m=>({start:m.index,end:m.index+m[0].length}));
}
