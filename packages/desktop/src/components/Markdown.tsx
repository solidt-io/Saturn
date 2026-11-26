import type { JSX } from "solid-js";
import { openLink } from "../browser.ts";

type Block =
  | { t: "code"; lang: string; text: string }
  | { t: "h"; level: number; text: string }
  | { t: "list"; ordered: boolean; items: string[] }
  | { t: "quote"; text: string }
  | { t: "table"; head: string[]; rows: string[][] }
  | { t: "hr" }
  | { t: "p"; text: string };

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

const INLINE = /(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)|\*\*([^*]+)\*\*|__([^_]+)__|\[([^\]]+)\]\(([^)\s]+)\)|(?<![\w*])\*(?!\s)([^*\n]+?)\*(?!\w)|(?<!\w)_(?!\s)([^_\n]+?)_(?!\w)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

function link(href: string, label: JSX.Element): JSX.Element {
  return (
    <a
      href={href}
      onClick={(e) => {
        e.preventDefault();
        if (/^https?:/.test(href)) openLink(href);
      }}
      title={href}
    >
      {label}
    </a>
  );
}

export function inline(text: string): JSX.Element[] {
  const out: JSX.Element[] = [];
  let last = 0;
  for (const m of text.matchAll(INLINE)) {
    if (m.index > last) out.push(text.slice(last, m.index));
    if (m[1]) out.push(<code>{m[2]}</code>);
    else if (m[3] || m[4]) out.push(<strong>{inline(m[3] ?? m[4])}</strong>);
    else if (m[5]) out.push(link(m[6], inline(m[5])));
    else if (m[7] || m[8]) out.push(<em>{inline(m[7] ?? m[8])}</em>);
    else if (m[9]) out.push(link(m[9], m[9]));
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

function lines(text: string): JSX.Element[] {
  return text.split("\n").flatMap((l, i) => (i ? [<br />, ...inline(l)] : inline(l)));
}

function block(b: Block): JSX.Element {
  switch (b.t) {
    case "code":
      return (
        <pre class="md-code" data-lang={b.lang || undefined}>
          <code>{b.text}</code>
        </pre>
      );
    case "h":
      return <div class={`md-h md-h${Math.min(b.level, 4)}`}>{inline(b.text)}</div>;
    case "hr":
      return <hr />;
    case "list": {
      const items = b.items.map((it) => <li>{inline(it)}</li>);
      return b.ordered ? <ol>{items}</ol> : <ul>{items}</ul>;
    }
    case "quote":
      return <blockquote>{lines(b.text)}</blockquote>;
    case "table":
      return (
        <div class="md-table">
          <table>
            <thead>
              <tr>{b.head.map((c) => <th>{inline(c)}</th>)}</tr>
            </thead>
            <tbody>
              {b.rows.map((r) => (
                <tr>{r.map((c) => <td>{inline(c)}</td>)}</tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "p":
      return <p>{lines(b.text)}</p>;
  }
}

export function Markdown(p: { text: string }) {
  return <div class="md">{blocks(p.text).map(block)}</div>;
}
