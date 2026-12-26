import { For, Show, createMemo, createSignal, createEffect, on } from "solid-js";
import type { ForgeDetail } from "@saturn/protocol";
import { Markdown } from "./Markdown.tsx";
import { numberedLines, splitPatch, pairedLines, type PatchLine } from "../reviewDiff.ts";
import { Icon } from "../ui/Icon.tsx";

export function ReviewDiff(p: {
  comments?: ForgeDetail["comments"];
  revision: string;
  diff: string;
  open?: (path: string, line?: number) => void;
}) {
  const [split, setSplit] = createSignal(false);
  const files = createMemo(() => splitPatch(p.diff));
  const [selected, setSelected] = createSignal("");
  const [query, setQuery] = createSignal("");
  const [reviewed, setReviewed] = createSignal(new Set<string>());
  const storage = () => "saturn.review.viewed." + p.revision.slice(0, p.revision.lastIndexOf(":"));
  createEffect(
    on(
      () => p.revision,
      (revision) => {
        try {
          const saved = JSON.parse(localStorage.getItem(storage()) ?? "null");
          setReviewed(new Set<string>(saved?.revision === revision ? saved.paths : []));
        } catch {
          setReviewed(new Set<string>());
        }
      },
    ),
  );
  function mark(path: string) {
    const next = new Set(reviewed());
    if (!next.delete(path)) next.add(path);
    setReviewed(next);
    try {
      localStorage.setItem(storage(), JSON.stringify({ revision: p.revision, paths: [...next] }));
    } catch {}
  }
  const [list, setList] = createSignal(true);
  const filtered = createMemo(() => files().filter((f) => f.path.toLowerCase().includes(query().trim().toLowerCase())));
  const current = createMemo(() => filtered().find((f) => f.path === selected()) ?? filtered()[0]);
  const index = () => filtered().indexOf(current());
  return (
    <div class="review-diff" tabindex="-1">
      <div class="diff-head">
        <button
          class="icon-btn"
          title="Changed files"
          aria-label="Toggle changed files"
          aria-expanded={list()}
          onClick={() => setList((v) => !v)}
        >
          <Icon name="rows" />
        </button>
        <strong>
          {files().length} {files().length === 1 ? "file" : "files"}
        </strong>
        <span class="muted">{reviewed().size} viewed</span>
        <span class="grow" />
        <button class="btn small" aria-label="Split diff" aria-pressed={split()} onClick={() => setSplit((v) => !v)}>
          {split() ? "Unified" : "Split"}
        </button>
        <button
          class="icon-btn"
          aria-label="Previous file"
          disabled={index() <= 0}
          onClick={() => setSelected(filtered()[index() - 1].path)}
        >
          <Icon name="back" />
        </button>
        <button
          class="icon-btn"
          aria-label="Next file"
          disabled={index() < 0 || index() >= filtered().length - 1}
          onClick={() => setSelected(filtered()[index() + 1].path)}
        >
          <Icon name="forward" />
        </button>
      </div>
      <div class="diff-body">
        <Show when={list()}>
          <aside aria-label="Changed files">
            <input
              type="search"
              aria-label="Filter changed files"
              placeholder="Filter files"
              onInput={(e) => setQuery(e.currentTarget.value)}
            />
            <For each={filtered()}>
              {(f) => (
                <button
                  class="diff-path"
                  title={f.path}
                  aria-current={current() === f}
                  onClick={() => setSelected(f.path)}
                >
                  <span data-kind={f.kind}>{reviewed().has(f.path) ? "✓" : f.kind[0].toUpperCase()}</span>
                  <span>{f.path}</span>
                  <small class="plus">+{f.additions}</small>
                  <small class="minus">−{f.deletions}</small>
                </button>
              )}
            </For>
          </aside>
        </Show>
        <Show
          keyed
          when={current()}
          fallback={
            <p class="hint pad">
              {files().length
                ? "No matching files"
                : p.diff.trim()
                  ? "Unable to display this patch. Try opening the local review or the original PR."
                  : "No changes in this revision."}
            </p>
          }
        >
          {(f) => {
            const rows = numberedLines(f);
            const [limit, setLimit] = createSignal(800);
            const canOpen = () => !!p.open && !f.binary && f.kind !== "deleted";
            const pairs = createMemo(() => (split() ? pairedLines(rows) : []));
            const notes = createMemo(() => {
              const groups = new Map<number, ForgeDetail["comments"]>();
              for (const c of p.comments ?? []) {
                if (c.path !== f.path || !c.line || !c.body) continue;
                if (!groups.has(c.line)) groups.set(c.line, []);
                groups.get(c.line)!.push(c);
              }
              return groups;
            });
            const inline = (line: number | null | undefined) => (
              <For each={line ? notes().get(line) : undefined}>
                {(c) => (
                  <div class="diff-note">
                    <strong>{c.author}</strong>
                    <Markdown text={c.body!} />
                  </div>
                )}
              </For>
            );
            function render(row: PatchLine, side?: "left" | "right") {
              return (
                <div class="diff-line" data-kind={row.kind}>
                  <Show when={side !== "right"}>
                    <span>{row.old}</span>
                  </Show>
                  <Show when={side !== "left"}>
                    <Show when={canOpen() && row.line} fallback={<span>{row.line}</span>}>
                      <button
                        title={"Open line " + row.line + " in editor"}
                        aria-label={"Open line " + row.line}
                        onClick={() => p.open?.(f.path, row.line!)}
                      >
                        {row.line}
                      </button>
                    </Show>
                  </Show>
                  <code>{row.text}</code>
                </div>
              );
            }
            const total = () => (split() ? pairs().length : rows.length);
            return (
              <section class="diff-file">
                <div class="diff-head">
                  <strong title={f.path}>
                    {f.kind === "renamed" ? f.before + " → " : ""}
                    {f.path}
                  </strong>
                  <label>
                    <input type="checkbox" checked={reviewed().has(f.path)} onChange={() => mark(f.path)} />
                    Viewed
                  </label>
                  <Show when={canOpen()}>
                    <button
                      class="btn small"
                      onClick={() => p.open?.(f.path, rows.find((r) => r.kind === "add")?.line ?? 1)}
                    >
                      <Icon name="pencil" size={12} />
                      Open file
                    </button>
                  </Show>
                </div>
                <div class="diff-scroll">
                  <Show
                    when={rows.length}
                    fallback={
                      <p class="hint pad">
                        {f.binary
                          ? "Binary file"
                          : f.kind === "renamed"
                            ? "Renamed without content changes"
                            : "No text changes"}
                      </p>
                    }
                  >
                    <Show
                      when={split()}
                      fallback={
                        <For each={rows.slice(0, limit())}>
                          {(row) => (
                            <>
                              {render(row)}
                              {inline(row.line)}
                            </>
                          )}
                        </For>
                      }
                    >
                      <For each={pairs().slice(0, limit())}>
                        {(pair) => (
                          <>
                            <div class="diff-pair">
                              {pair.left ? render(pair.left, "left") : <div />}
                              {pair.right ? render(pair.right, "right") : <div />}
                            </div>
                            {inline(pair.right?.line)}
                          </>
                        )}
                      </For>
                    </Show>
                  </Show>
                  <Show when={limit() < total()}>
                    <button class="btn" onClick={() => setLimit((n) => n + 800)}>
                      Show more lines ({total() - limit()} remaining)
                    </button>
                  </Show>
                </div>
              </section>
            );
          }}
        </Show>
      </div>
    </div>
  );
}
