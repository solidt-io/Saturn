import { For, Show, createMemo, createSignal, onMount, onCleanup, createEffect } from "solid-js";
import type { DocEntry, DocLibrary, DocPage, DocRequest } from "@saturn/protocol";
import { Icon } from "../ui/Icon.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { renderPage } from "./markdown.ts";
import "./documents.css";

interface Props {
  initial?: number;
  webOrigin?: string;
  name: string;
  request: (request: DocRequest) => Promise<DocLibrary>;
  tasks: { id: string; title: string }[];
  filter?: string;
  back: (task?: string) => void;
  draftKey?: string;
}

const drafts = new Map<string, DocPage>();
const date = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
const templates = [
  [
    "lanes",
    "Project brief",
    "Goals, milestones and risks",
    "## Why now?\n\n## Goals\n\n- \n\n## Milestones\n\n| Milestone | Owner | Target |\n| --- | --- | --- |\n| | | |\n\n## Risks\n\n",
  ],
  [
    "calendar",
    "Meeting notes",
    "Agenda, decisions and follow-up",
    "## Attendees\n\n## Agenda\n\n- \n\n## Decisions\n\n## Follow-up\n\n- [ ] ",
  ],
  [
    "check",
    "Decision record",
    "Context, options and outcome",
    "## Context\n\n## Options considered\n\n## Decision\n\n> Proposed\n\n## Consequences\n\n",
  ],
] as const;
const formatting = [
  ["Heading", "H2", "## ", "", "Heading"],
  ["Bold", "B", "**", "**", "bold text"],
  ["Italic", "I", "*", "*", "italic text"],
  ["List", "• List", "- ", "", "Item"],
  ["Checklist", "☑", "- [ ] ", "", "Task"],
  ["Quote", "❝", "> ", "", "Quote"],
  ["Code", "</>", "`", "`", "code"],
  ["Code block", "{ }", "\n```\n", "\n```\n", "code"],
  ["Link", "Link", "[", "](https://)", "Link text"],
  ["Table", "Table", "\n| ", " | Notes |\n| --- | --- |\n| Item | Details |\n", "Name"],
];

export function Documents(p: Props) {
  const [data, setData] = createSignal<DocLibrary>({ pages: [], page: null, history: [] });
  const [edit, setEdit] = createSignal<DocPage>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [filter, setFilter] = createSignal(p.filter);
  const [query, setQuery] = createSignal("");
  const [results, setResults] = createSignal<DocEntry[]>();
  const [copied, setCopied] = createSignal(false);
  const [history, setHistory] = createSignal(false);
  const [tree, setTree] = createSignal(true);
  const [split, setSplit] = createSignal(true);
  const [folded, setFolded] = createSignal(new Set<number>());
  const [conflict, setConflict] = createSignal(false);
  const [resume, setResume] = createSignal(p.draftKey ? drafts.get(p.draftKey) : undefined);
  let input: HTMLTextAreaElement | undefined;
  let article: HTMLElement | undefined;
  let file!: HTMLInputElement;
  let root!: HTMLDivElement;
  let alive = true;
  const page = () => data().page;
  const current = () => edit() ?? page();
  const revision = () => data().history.find((x) => x.version === page()?.version);
  const entries = () => data().pages;
  const byId = createMemo(() => new Map(entries().map((x) => [x.id, x])));
  const entry = (id?: number | null) => (id ? byId().get(id) : undefined);
  const selected = () => entry(current()?.id);
  const older = () => !!page() && !edit() && page()!.version !== selected()?.version;
  const task = () => p.tasks.find((t) => t.id === current()?.task);
  const visible = () => (results() ?? entries()).filter((x) => !filter() || x.task === filter());
  const flat = () => !!filter() || !!query();
  const branches = createMemo(() => {
    const groups = new Map<number | null, DocEntry[]>();
    for (const x of entries()) {
      if (!groups.has(x.parent)) groups.set(x.parent, []);
      groups.get(x.parent)!.push(x);
    }
    return groups;
  });
  const children = (id: number | null) => branches().get(id) ?? [];
  const parents = (id: number | null | undefined) => {
    const path: DocEntry[] = [];
    let e = entry(id);
    while (e && !path.includes(e)) {
      path.unshift(e);
      e = entry(e.parent);
    }
    return path;
  };
  const content = createMemo(() => current()?.body ?? "");
  const rendered = createMemo(() => renderPage(content()));
  function change(fields: Partial<DocPage>) {
    setEdit((d) => d && { ...d, ...fields });
  }
  function resetDraft() {
    if (p.draftKey) drafts.delete(p.draftKey);
    setResume(undefined);
    setEdit(undefined);
    setConflict(false);
    setError("");
  }
  createEffect(() => {
    const draft = edit();
    if (draft && p.draftKey) drafts.set(p.draftKey, draft);
  });
  async function leave() {
    if (busy()) return false;
    if (
      (edit() || resume()) &&
      !(await confirmSheet({
        title: "Discard your draft?",
        body: "Unsaved changes to this page will be lost.",
        ok: "Discard",
        danger: true,
      }))
    )
      return false;
    resetDraft();
    return true;
  }
  function hideNavigation() {
    if (root.clientWidth < 720) setTree(false);
  }
  async function load(req: DocRequest) {
    if (busy()) return;
    setBusy(true);
    setError("");
    try {
      const next = await p.request(req);
      if (!alive) return;
      setData(next);
      setCopied(false);
      if (p.webOrigin === location.origin && req.action !== "list")
        window.history.replaceState(null, "", next.page ? "#page-" + next.page.id : location.pathname);
      if (req.action === "save" || req.action === "remove") {
        resetDraft();
        setQuery("");
        setResults(undefined);
        setHistory(false);
        if (next.page?.task !== filter()) setFilter(undefined);
      }
      if (next.page) {
        const expanded = new Set(folded());
        for (const ancestor of parents(next.page.parent)) expanded.delete(ancestor.id);
        setFolded(expanded);
        hideNavigation();
        article?.scrollTo(0, 0);
      }
    } catch (e) {
      if (req.action === "save" && req.page.id) setConflict(true);
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  async function open(id: number, version?: number) {
    if (!(await leave())) return;
    setHistory(version !== undefined);
    await load({ action: "read", id, version });
  }
  async function create(parent: number | null = null, body = "", title = "") {
    if (!(await leave())) return;
    editPage({ id: 0, version: 0, parent, task: filter() ?? null, title, body });
  }
  function editPage(draft: DocPage) {
    setHistory(false);
    setEdit(draft);
    setSplit(root.clientWidth >= 900);
    hideNavigation();
    queueMicrotask(() => root.querySelector<HTMLInputElement>(".docs-title")?.focus());
  }
  function save(copy = false) {
    const d = edit();
    if (!d || !d.title.trim() || busy()) return;
    if (new Blob([d.body]).size > 262144) {
      setError("Page exceeds 256 KiB.");
      return;
    }
    void load({ action: "save", page: copy ? { ...d, id: 0, version: 0, title: d.title + " (copy)", parent: null } : d });
  }
  async function remove() {
    const d = page();
    if (
      !d ||
      !(await confirmSheet({
        title: "Delete this page?",
        body: "This also deletes every revision of “" + d.title + "”.",
        ok: "Delete",
        danger: true,
      }))
    )
      return;
    await load({ action: "remove", id: d.id, version: d.version });
  }
  function insert(before: string, after: string, placeholder: string) {
    if (!input || busy()) return;
    const start = input.selectionStart;
    const value = input.value.slice(start, input.selectionEnd) || placeholder;
    input.setRangeText(before + value + after, start, input.selectionEnd, "end");
    change({ body: input.value });
    input.focus();
    input.setSelectionRange(start + before.length, start + before.length + value.length);
  }
  function download() {
    const d = current();
    if (!d) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([d.body], { type: "text/markdown" }));
    link.download = d.title.replace(/[^\p{L}\p{N} _.-]/gu, "_") + ".md";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  }
  function navigateLink(e: MouseEvent) {
    const a = (e.target as Element).closest("a");
    const href = a?.getAttribute("href");
    if (!href) return;
    if (href.startsWith("#page-")) {
      e.preventDefault();
      void open(Number(href.slice(6)));
    } else if (window.saturnHost) {
      e.preventDefault();
      void window.saturnHost.openExternal(href);
    }
  }
  function key(e: KeyboardEvent) {
    if (!edit() || !(e.metaKey || e.ctrlKey)) return;
    const k = e.key.toLowerCase();
    if (k === "s") {
      e.preventDefault();
      e.stopPropagation();
      save();
    }
    if (e.target === input && (k === "b" || k === "i")) {
      e.preventDefault();
      const mark = k === "b" ? "**" : "*";
      insert(mark, mark, "text");
    }
  }
  createEffect(() => {
    const q = query().trim();
    if (!q) {
      setResults(undefined);
      return;
    }
    let stale = false;
    const timer = setTimeout(
      () =>
        void p
          .request({ action: "list", query: q })
          .then((r) => {
            if (!stale) setResults(r.pages);
          })
          .catch((e) => {
            if (!stale) setError(String(e));
          }),
      180,
    );
    onCleanup(() => {
      stale = true;
      clearTimeout(timer);
    });
  });
  const unload = (e: BeforeUnloadEvent) => {
    if (edit()) {
      e.preventDefault();
      e.returnValue = true;
    }
  };
  onMount(() => {
    window.addEventListener("beforeunload", unload);
    if (p.initial) void load({ action: "read", id: p.initial });
    else void load({ action: "list" });
  });
  onCleanup(() => {
    if (p.webOrigin === location.origin) window.history.replaceState(null, "", location.pathname);
    alive = false;
    window.removeEventListener("beforeunload", unload);
  });
  function Branch(b: { parent: number | null; depth: number }) {
    return (
      <For each={b.depth === 0 && flat() ? visible() : children(b.parent)}>
        {(item) => (
          <>
            <div
              class="docs-row"
              classList={{ active: current()?.id === item.id }}
              style={{ "padding-left": Math.min(96, b.depth * 14) + "px" }}
            >
              <Show when={!flat() && children(item.id).length} fallback={<Icon name="doc" size={14} />}>
                <button
                  aria-label={"Toggle " + item.title}
                  onClick={() => {
                    const set = new Set(folded());
                    if (!set.delete(item.id)) set.add(item.id);
                    setFolded(set);
                  }}
                >
                  <Icon name={folded().has(item.id) ? "chev-r" : "chev-d"} size={14} />
                </button>
              </Show>
              <button class="docs-name" title={item.title} onClick={() => open(item.id)}>
                {item.title}
              </button>
              <button aria-label={"New child of " + item.title} onClick={() => create(item.id)}>
                <Icon name="plus" size={14} />
              </button>
            </div>
            <Show when={!flat() && !folded().has(item.id) && children(item.id).length}>
              <Branch parent={item.id} depth={b.depth + 1} />
            </Show>
          </>
        )}
      </For>
    );
  }
  return (
    <div ref={root} class="docs" onKeyDown={key}>
      <header class="docs-head">
        <button
          class="btn"
          onClick={() => {
            if (!busy()) p.back();
          }}
          disabled={busy() || !!edit()}
        >
          <Icon name="back" size={14} /> Tasks
        </button>
        <button class="btn" aria-pressed={tree()} onClick={() => setTree(!tree())}>
          <Icon name="wiki" size={15} /> Docs
        </button>
        <span class="docs-scope">{p.name}</span>
        <span class="grow" />
        <Show when={!edit() && page()}>
          <Show when={p.webOrigin}>
            <button
              class="btn"
              onClick={async () => {
                const url = p.webOrigin + "/#page-" + page()!.id;
                try {
                  await navigator.clipboard.writeText(url);
                  setCopied(true);
                } catch {
                  setError("Page link · " + url);
                }
              }}
            >
              <Icon name="link" size={14} />
              {copied() ? "Copied" : "Copy link"}
            </button>
          </Show>
          <button class="btn" onClick={download}>
            Export .md
          </button>
          <button class="btn" aria-pressed={history()} onClick={() => setHistory(!history())}>
            <Icon name="clock" size={14} /> History
          </button>
          <Show
            when={!older()}
            fallback={
              <button class="btn" onClick={() => open(page()!.id)}>
                Latest version
              </button>
            }
          >
            <button class="btn" disabled={busy()} onClick={() => open(page()!.id)}>
              Refresh
            </button>
          </Show>
          <button class="btn primary" disabled={busy()} onClick={() => editPage({ ...page()!, version: selected()!.version })}>
            <Icon name="pencil" size={14} />
            {older() ? "Restore as draft" : "Edit"}
          </button>
        </Show>
        <Show when={edit()}>
          <button class="btn" aria-pressed={split()} onClick={() => setSplit(!split())}>
            Preview
          </button>
          <button class="btn" disabled={busy()} onClick={leave}>
            Cancel
          </button>
          <button class="btn primary" disabled={busy() || !edit()?.title.trim()} title="Ctrl / Cmd + S" onClick={() => save()}>
            {busy() ? "Saving…" : "Save page"}
          </button>
        </Show>
      </header>
      <Show when={error()}>
        <div role="alert" class="docs-alert">
          {error()}{" "}
          <Show when={conflict()}>
            Your draft is still here.{" "}
            <button class="btn" onClick={() => save(true)}>
              Save a copy
            </button>
          </Show>
        </div>
      </Show>
      <Show when={resume() && !edit()}>
        <div class="docs-alert">
          Unsaved draft · {resume()!.title}{" "}
          <button class="btn" onClick={() => editPage(resume()!)}>
            Resume editing
          </button>
          <button class="btn" onClick={resetDraft}>
            Discard
          </button>
        </div>
      </Show>
      <div class="docs-main">
        <Show when={tree()}>
          <aside class="docs-tree">
            <input
              type="search"
              disabled={busy()}
              aria-label="Search pages"
              placeholder="Search pages and content"
              maxLength={120}
              value={query()}
              onInput={(e) => setQuery(e.currentTarget.value)}
            />
            <Show when={filter()}>
              <button class="btn" aria-label="Clear task filter" onClick={() => setFilter(undefined)}>
                <span class="docs-name">{p.tasks.find((t) => t.id === filter())?.title ?? filter()}</span>
                <Icon name="x" size={14} />
              </button>
            </Show>
            <div class="docs-heading">
              {flat() ? "Results" : "Pages"} <span class="grow" />
              {visible().length}
            </div>
            <div class="docs-pages">
              <Branch parent={null} depth={0} />
              <Show when={!visible().length}>
                <p class="muted">{busy() ? "Loading…" : flat() ? "No matching pages" : "No pages yet"}</p>
              </Show>
            </div>
            <button class="btn" disabled={busy()} onClick={() => create()}>
              <Icon name="plus" />
              New page
            </button>
            <Show when={!edit() && !page()}>
              <button
                class="btn"
                disabled={busy()}
                onClick={() => {
                  setQuery("");
                  void load({ action: "list" });
                }}
              >
                Refresh pages
              </button>
            </Show>
            <input
              ref={file}
              type="file"
              accept=".md,.markdown,text/markdown"
              hidden
              onChange={async () => {
                const f = file.files?.[0];
                file.value = "";
                if (!f) return;
                if (f.size > 262144) {
                  setError("Page exceeds 256 KiB.");
                  return;
                }
                await create(null, await f.text(), f.name.replace(/\.md$|\.markdown$/i, ""));
              }}
            />
            <button class="btn" disabled={busy()} onClick={() => file.click()}>
              Import Markdown
            </button>
          </aside>
        </Show>
        <Show
          when={current()}
          fallback={
            <main class="docs-welcome">
              <Icon name="wiki" size={32} />
              <h1>{filter() ? "Linked pages" : p.name + " docs"}</h1>
              <p>
                {filter()
                  ? p.tasks.find((t) => t.id === filter())?.title
                  : "Keep plans, decisions and guides alongside your tasks."}
              </p>
              <button class="btn primary" disabled={busy()} onClick={() => create()}>
                <Icon name="plus" />
                Create a page
              </button>
              <div class="docs-templates">
                <For each={templates}>
                  {([icon, title, hint, body]) => (
                    <button disabled={busy()} onClick={() => create(null, body, title)}>
                      <Icon name={icon} size={19} />
                      <strong>{title}</strong>
                      <span>{hint}</span>
                    </button>
                  )}
                </For>
              </div>
              <Show when={visible().length}>
                <div class="docs-heading">Recently updated</div>
              </Show>
              <For each={[...visible()].sort((a, b) => b.updated - a.updated).slice(0, 8)}>
                {(d) => (
                  <button class="docs-recent" onClick={() => open(d.id)}>
                    <Icon name="doc" />
                    <strong>{d.title}</strong>
                    <span>
                      {d.author} · {date(d.updated)}
                    </span>
                  </button>
                )}
              </For>
            </main>
          }
        >
          <Show when={edit()}>
            {(d) => (
              <fieldset class="docs-editor" disabled={busy()}>
                <input
                  class="docs-title"
                  placeholder="Untitled page"
                  aria-label="Page title"
                  maxLength={128}
                  value={d().title}
                  onInput={(e) => change({ title: e.currentTarget.value })}
                />
                <div class="docs-fields">
                  <label>
                    Parent
                    <select
                      aria-label="Parent page"
                      value={String(d().parent ?? "")}
                      onChange={(e) => change({ parent: Number(e.currentTarget.value) || null })}
                    >
                      <option value="">Top level</option>
                      <For each={entries().filter((x) => !parents(x.id).some((a) => a.id === d().id))}>
                        {(x) => <option value={x.id}>{x.title}</option>}
                      </For>
                    </select>
                  </label>
                  <label>
                    Task
                    <select
                      aria-label="Linked task"
                      value={d().task ?? ""}
                      onChange={(e) => change({ task: e.currentTarget.value || null })}
                    >
                      <option value="">No task</option>
                      <For each={p.tasks}>{(x) => <option value={x.id}>{x.title}</option>}</For>
                    </select>
                  </label>
                </div>
                <div class="docs-tools">
                  <For each={formatting}>
                    {([name, label, start, end, value]) => (
                      <button aria-label={name} title={name} onClick={() => insert(start, end, value)}>
                        {label}
                      </button>
                    )}
                  </For>
                  <select
                    aria-label="Insert page link"
                    onChange={(e) => {
                      const target = entry(Number(e.currentTarget.value));
                      if (target) insert("[", "](#page-" + target.id + ")", target.title.replace(/[\[\]\\]/g, ""));
                      e.currentTarget.value = "";
                    }}
                  >
                    <option value="">Link page</option>
                    <For each={entries()}>{(x) => <option value={x.id}>{x.title}</option>}</For>
                  </select>
                </div>
                <textarea
                  ref={input}
                  aria-label="Markdown"
                  placeholder="Write in Markdown…"
                  value={d().body}
                  onInput={(e) => change({ body: e.currentTarget.value })}
                />
                <div class="docs-footer">
                  Markdown · {content().trim().split(/\s+/).filter(Boolean).length} words <span class="grow" /> Draft
                </div>
              </fieldset>
            )}
          </Show>
          <Show when={!edit() || split()}>
            <article ref={article} class="docs-reader">
              <div class="docs-paper">
                <div class="docs-path">
                  <For each={parents(current()?.parent)}>
                    {(x) => (
                      <>
                        <button onClick={() => open(x.id)}>{x.title}</button> /{" "}
                      </>
                    )}
                  </For>
                  {edit() ? "Preview" : older() ? "Previous version" : "Docs"}
                </div>
                <h1>{current()?.title || "Untitled page"}</h1>
                <Show when={!edit()}>
                  <div class="docs-meta">
                    {revision()?.author || "Owner"} · {revision() && date(revision()!.updated)} · v{page()?.version}
                  </div>
                  <Show when={task()}>
                    {(x) => (
                      <button class="btn docs-ticket" onClick={() => p.back(x().id)}>
                        <Icon name="link" size={14} />
                        {x().title}
                      </button>
                    )}
                  </Show>
                </Show>
                <div class="docs-prose" onClick={navigateLink} innerHTML={rendered().html} />
                <Show when={!edit() && !older()}>
                  <div class="docs-bottom">
                    <button class="btn" onClick={() => create(page()!.id)}>
                      <Icon name="plus" size={14} />
                      Child page
                    </button>
                    <span class="grow" />
                    <button
                      class="btn"
                      onClick={remove}
                      disabled={busy() || !!children(page()!.id).length}
                      title="Move child pages before deleting"
                    >
                      <Icon name="trash" size={14} />
                      Delete page
                    </button>
                  </div>
                </Show>
              </div>
            </article>
          </Show>
          <Show
            when={history() && !edit()}
            fallback={
              <Show when={!edit() && rendered().headings.length}>
                <aside class="docs-outline">
                  <div class="docs-heading">On this page</div>
                  <For each={rendered().headings}>
                    {(h) => (
                      <button
                        style={{ "padding-left": Math.max(0, h.level - 2) * 12 + "px" }}
                        onClick={() => article?.querySelector("#" + h.id)?.scrollIntoView({ block: "start" })}
                      >
                        {h.title}
                      </button>
                    )}
                  </For>
                </aside>
              </Show>
            }
          >
            <aside class="docs-history">
              <div class="docs-heading">Version history</div>
              <For each={data().history}>
                {(v) => (
                  <button aria-pressed={page()?.version === v.version} onClick={() => open(page()!.id, v.version)}>
                    <strong>
                      v{v.version} · {v.title}
                    </strong>
                    <small>
                      {v.author ?? "Owner"} · {date(v.updated)}
                    </small>
                  </button>
                )}
              </For>
            </aside>
          </Show>
        </Show>
      </div>
    </div>
  );
}
