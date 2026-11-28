import type { JSX } from "solid-js";
import { blocks, spans } from "@saturn/protocol/markdown";
import type { Block, Span } from "@saturn/protocol/markdown";
import { openLink } from "../browser.ts";

function span(s: Span): JSX.Element {
  switch (s.t) {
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
