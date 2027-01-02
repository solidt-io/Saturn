import { createLeader, type Command } from "./Leader.tsx";
import { keyboard } from "../vimMode.ts";
import { createResource, For, Show, createMemo, createSelector, createSignal, createEffect, on, onMount, onCleanup } from "solid-js";
import type { ForgeDetail } from "@saturn/protocol";
import { Markdown } from "./Markdown.tsx";
import { numberedLines, splitPatch, pairedLines, type PatchLine } from "../reviewDiff.ts";
import { Icon } from "../ui/Icon.tsx";

export function ReviewDiff(p: {
  summary?: () => void;
  reviewers?: () => void;
  comments?: ForgeDetail["comments"];
  revision: string;
  diff: string;
  load?: (path:string)=>Promise<string>;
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
  let root!: HTMLDivElement;
  let firstG = 0;
  let pending = "";
  let deadline = 0;
  const [cursor, setCursor] = createSignal(-1);
  const isCurrent = createSelector(cursor);
  const [loaded] = createResource(()=>p.load && current() ? {path:current().path,revision:p.revision} : false,
    async ({path})=>splitPatch(await p.load!(path))[0]);
  const visibleFile = () => !p.load ? current() : loaded.loading || loaded.error ? undefined : loaded();
  const rows = createMemo(() => {const file=visibleFile();return file ? numberedLines(file) : [];});
  const [limit, setLimit] = createSignal(800);
  function focus() {
    root.focus({ preventScroll: true });
  }
  function move(index: number) {
    const target = Math.min(rows().length - 1, Math.max(index, 0));
    if (target < 0) return;
    setLimit((prev) => Math.max(prev, target + 1));
    setCursor(target);
    focus();
    queueMicrotask(() =>
      root.querySelector(".diff-line.vim-line")?.scrollIntoView({ block: "nearest", inline: "nearest" }),
    );
  }
  createEffect(
    on(current, () => {
      setLimit(800);
      setCursor(-1);
      root.querySelector(".diff-scroll")?.scrollTo(0, 0);
    }),
  );
  function adjacent(delta: number) {
    const file = filtered()[index() + delta];
    if (file) {
      setSelected(file.path);
      move(0);
      root.querySelector(".diff-path[aria-current=true]")?.scrollIntoView({ block: "nearest" });
    }
  }
  function change(delta: number) {
    const all = rows();
    for (let i = cursor() + delta; i >= 0 && i < all.length; i += delta) {
      if (all[i].text.startsWith("@@ ")) {
        move(i);
        return;
      }
    }
    adjacent(delta);
  }
  function openLine() {
    const file = visibleFile();
    if (!file || file.binary || file.kind === "deleted") return;
    const line =
      rows()[cursor()]?.line ??
      rows()
        .slice(Math.max(0, cursor()))
        .find((r) => r.line)?.line ??
      rows().findLast((r) => r.line)?.line;
    p.open?.(file.path, line ?? 1);
  }
  function find() {
    setList(true);
    queueMicrotask(() => root.querySelector<HTMLInputElement>("input[type=search]")?.focus());
  }
  const leader = createLeader(() => {
    const commands: Command[] = [
      { key: "e", label: "Toggle changed files", run: () => setList((v) => !v) },
      { key: "/", label: "Filter files", run: find },
      { key: "s", label: "Split or unified", run: () => setSplit((v) => !v) },
      { key: "j", label: "Next file", run: () => adjacent(1) },
      { key: "k", label: "Previous file", run: () => adjacent(-1) },
      {
        key: "h",
        label: "Changes",
        children: [
          { key: "n", label: "Next hunk", run: () => change(1) },
          { key: "p", label: "Previous hunk", run: () => change(-1) },
        ],
      },
    ];
    if (current()) commands.push({ key: "v", label: "Toggle viewed", run: () => mark(current().path) });
    if (p.open && current() && !current().binary && current().kind !== "deleted")
      commands.push({ key: "o", label: "Open line in editor", run: openLine });
    if (p.reviewers) commands.push({ key: "r", label: "Manage reviewers", run: p.reviewers });
    if (p.summary) commands.push({ key: "q", label: "PR summary", run: () => p.summary?.() });
    return commands;
  });
  function navigate(e: KeyboardEvent) {
    if (
      !keyboard() ||
      e.defaultPrevented ||
      e.metaKey ||
      e.altKey ||
      e.isComposing ||
      !root.getClientRects().length ||
      !(e.target instanceof Element)
    )
      return;
    if (
      e.target.closest("dialog,[role=dialog],[data-popover=open]") ||
      document.querySelector("dialog[open],[data-popover=open]")
    )
      return;
    if (e.target.matches("input[type=search]") && root.contains(e.target)) {
      if (e.key === "Enter" || e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") setQuery("");
        move(0);
        focus();
      }
      return;
    }
    if (e.target.closest("input,textarea,select,[contenteditable=true]")) return;
    if (
      !root.contains(e.target) &&
      !(root.closest(".review-page") && (e.target === document.body || e.target.closest(".review-detail")))
    )
      return;
    if (leader.handle(e)) return;
    const key = e.key;
    const before = Date.now() < deadline ? pending : "";
    pending = "";
    if (e.ctrlKey) {
      if (key === "d" || key === "u") {
        const half = Math.max(1, Math.floor((root.querySelector(".diff-scroll")?.clientHeight ?? 400) / 42));
        move(cursor() + (key === "d" ? half : -half));
      } else if (key === "h") {
        setList(true);
        queueMicrotask(() => root.querySelector<HTMLElement>(".diff-path[aria-current=true]")?.focus());
      } else if (key === "l") move(Math.max(cursor(), 0));
      else return;
    } else if ((before === "[" || before === "]") && (key === "c" || key === "f")) {
      const delta = before === "]" ? 1 : -1;
      if (key === "c") change(delta);
      else adjacent(delta);
    } else if (key === "]" || key === "[") {
      pending = key;
      deadline = Date.now() + 1400;
    } else if (key === "j" || key === "k") {
      const delta = key === "j" ? 1 : -1;
      if (e.target.closest(".diff-path")) {
        adjacent(delta);
        root.querySelector<HTMLElement>(".diff-path[aria-current=true]")?.focus();
      } else move(cursor() + delta);
    } else if (key === "J" || key === "K") adjacent(key === "J" ? 1 : -1);
    else if (key === "h" || key === "l") root.querySelector(".diff-scroll")?.scrollBy(key === "l" ? 55 : -55, 0);
    else if (key === "g") {
      if (Date.now() - firstG < 1200) {
        move(0);
        firstG = 0;
      } else firstG = Date.now();
    } else if (key === "G") move(rows().length - 1);
    else if (key === "Enter" || key === "o") {
      if (key === "Enter" && e.target.closest("button")) return;
      openLine();
    } else if (key === "v" && current()) mark(current().path);
    else if (key === "/") find();
    else if (key === "q" && p.summary) p.summary();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
  onMount(() => document.addEventListener("keydown", navigate, true));
  onCleanup(() => document.removeEventListener("keydown", navigate, true));
  return (
    <div class="review-diff" ref={root} tabindex="0" aria-label="Review diff" role="region">
      <leader.Panel />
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
              onFocus={(e) => (e.currentTarget.dataset.escape = "self")}
              onBlur={(e) => delete e.currentTarget.dataset.escape}
              aria-label="Filter changed files"
              value={query()}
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
          when={visibleFile()}
          fallback={
            <p class="hint pad">
              {loaded.loading ? "Loading file…" : loaded.error ? String(loaded.error) : files().length
                ? "No matching files"
                : p.diff.trim()
                  ? "Unable to display this patch. Try opening the local review or the original PR."
                  : "No changes in this revision."}
            </p>
          }
        >
          {(f) => {
            const lines = rows();
            const positions = new Map(lines.map((r, i) => [r, i]));
            const canOpen = () => !!p.open && !f.binary && f.kind !== "deleted";
            const pairs = createMemo(() => (split() ? pairedLines(lines) : []));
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
                <div
                  class="diff-line"
                  data-kind={row.kind}
                  classList={{ "vim-line": keyboard() && isCurrent(positions.get(row)!) }}
                  onClick={(e) => {
                    if (keyboard() && !(e.target as Element).closest("button") && window.getSelection()?.isCollapsed)
                      move(positions.get(row)!);
                  }}
                >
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
            const total = () => (split() ? pairs().length : lines.length);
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
                      onClick={() => p.open?.(f.path, lines.find((r) => r.kind === "add")?.line ?? 1)}
                    >
                      <Icon name="pencil" size={12} />
                      Open file
                    </button>
                  </Show>
                </div>
                <div class="diff-scroll">
                  <Show
                    when={lines.length}
                    fallback={
                      <p class="hint pad">
                        {f.binary
                          ? "Binary file or patch unavailable"
                          : f.kind === "renamed"
                            ? "Renamed without content changes"
                            : "No text changes"}
                      </p>
                    }
                  >
                    <Show
                      when={split()}
                      fallback={
                        <For each={lines.slice(0, limit())}>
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
