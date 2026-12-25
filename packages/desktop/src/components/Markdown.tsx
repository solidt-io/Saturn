import katex from "katex";
import "katex/dist/katex.min.css";
import { Show, createContext, useContext } from "solid-js";
import type { JSX } from "solid-js";
import { blocks, spans } from "@saturn/protocol/markdown";
import type { Block, Span } from "@saturn/protocol/markdown";
import { openLink } from "../browser.ts";
import { FileImage } from "./Images.tsx";
import type { FileSource } from "./Images.tsx";

const Source = createContext<FileSource>();

function Picture(p: { path: string; alt: string }) {
  const from = useContext(Source);
  return (
    <Show when={from} fallback={<span class="md-noimg" title={p.path}>{p.alt || p.path}</span>}>
      <FileImage from={from!} path={p.path} alt={p.alt} />
    </Show>
  );
}

function math(source: string): JSX.Element {
  const displayMode = source.startsWith("$$") || source.startsWith("\\[");
  const width = source.startsWith("$") && !displayMode ? 1 : 2;
  const node = document.createElement("span");
  try {
    katex.render(source.slice(width, -width), node, {
      displayMode,
      trust: false,
      maxSize: 20,
      maxExpand: 1000,
    });
    return node;
  } catch {
    return source;
  }
}

function span(s: Span): JSX.Element {
  switch (s.t) {
    case "math":
      return math(s.text);
    case "text":
      return s.text;
    case "code":
      return <code>{s.text}</code>;
    case "strong":
      return <strong>{s.kids.map(span)}</strong>;
    case "em":
      return <em>{s.kids.map(span)}</em>;
    case "link":
      return (
        <a
          href={s.href}
          onClick={(e) => {
            e.preventDefault();
            if (/^https?:/.test(s.href)) openLink(s.href);
          }}
          title={s.href}
        >
          {s.kids.map(span)}
        </a>
      );
    case "image":
      return <Picture path={s.path} alt={s.alt} />;
  }
}

export function inline(text: string): JSX.Element[] {
  return spans(text).map(span);
}

function lines(text: string): JSX.Element[] {
  return text.split("\n").flatMap((l, i) => (i ? [<br />, ...inline(l)] : inline(l)));
}

function block(b: Block): JSX.Element {
  switch (b.t) {
    case "math":
      return math(b.text);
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

/** `from` is the message the text stands in; without it image files show as their names. */
export function Markdown(p: { text: string; from?: FileSource }) {
  return (
    <Source.Provider value={p.from}>
      <div class="md">{blocks(p.text).map(block)}</div>
    </Source.Provider>
  );
}
