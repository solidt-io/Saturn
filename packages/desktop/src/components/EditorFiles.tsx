import { For, Show, createMemo, createResource, createSignal, createEffect, onMount, on, onCleanup } from "solid-js";
import { call } from "../state.ts";
import { Icon } from "../ui/Icon.tsx";
import { setReferenceDrag } from "../t3/referenceDrag.ts";

type Entry = { name: string; directory: boolean };
export function EditorFiles(p: {
  id: string;
  current: string;
  visible: boolean;
  busy: boolean;
  open: (path: string) => void;
  hide: () => void;
  focusBuffer: () => void;
  focusRequest: number;
  find: () => void;
}) {
  const [expanded, setExpanded] = createSignal(new Set<string>());
  const [folders, setFolders] = createSignal(new Map<string, Entry[]>());
  const [pending, setPending] = createSignal(new Set<string>());
  const [error, setError] = createSignal("");
  const [cursor, setCursor] = createSignal("");
  let tree!: HTMLDivElement;
  let generation = 0;
  const parent = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf("/")));
  async function load(path: string) {
    if (pending().has(path)) return;
    const epoch = generation;
    setPending((prev) => new Set(prev).add(path));
    try {
      const rows = await call("editor.list", { sessionId: p.id, path });
      if (epoch === generation) setFolders((prev) => new Map(prev).set(path, rows));
    } catch (err) {
      if (epoch === generation) setError((err as Error).message);
    } finally {
      if (epoch === generation)
        setPending((prev) => {
          const next = new Set(prev);
          next.delete(path);
          return next;
        });
    }
  }
  function refresh() {
    generation++;
    setError("");
    setPending(new Set<string>());
    void load("");
    for (const path of expanded()) void load(path);
  }
  const rows = createMemo(() => {
    const out: string[] = [];
    const visit = (dir: string) => {
      for (const entry of folders().get(dir) ?? []) {
        const path = dir ? dir + "/" + entry.name : entry.name;
        out.push(entry.directory ? path + "/" : path);
        if (entry.directory && expanded().has(path)) visit(path);
      }
    };
    visit("");
    return out;
  });
  function move(path: string, focus = true) {
    setCursor(path);
    queueMicrotask(() => {
      const item = tree.querySelector<HTMLElement>('[tabindex="0"]');
      if (focus && p.visible) (item ?? tree).focus({ preventScroll: true });
      item?.scrollIntoView({ block: "nearest" });
    });
  }
  createEffect(
    on(
      () => p.visible,
      (show) => {
        if (show) refresh();
      },
    ),
  );
  createEffect(
    on(
      () => p.current,
      (path) => {
        if (!path) return;
        const next = new Set(expanded());
        for (let dir = parent(path); dir; dir = parent(dir)) {
          next.add(dir);
          if (!folders().has(dir)) void load(dir);
        }
        setExpanded(next);
        setCursor(path);
      },
    ),
  );
  createEffect(
    on(rows, (items) => {
      const active = document.activeElement === tree;
      if (items.includes(cursor())) move(cursor(), active);
      else if (items.length && !pending().size) move(items[0], active);
    }),
  );
  createEffect(
    on(
      () => p.focusRequest,
      (n) => {
        if (n) move(cursor() || rows()[0] || "");
      },
      { defer: true },
    ),
  );
  function activate(path: string) {
    if (!path.endsWith("/")) {
      if (path && !p.busy) p.open(path);
      return;
    }
    const dir = path.slice(0, -1);
    const next = new Set(expanded());
    if (!next.delete(dir)) {
      next.add(dir);
      void load(dir);
    }
    setExpanded(next);
    move(path);
  }
  function key(e: KeyboardEvent) {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const path = cursor(),
      dir = path.replace(/\/$/, "");
    const list = rows(),
      index = list.indexOf(path);
    const opened = path.endsWith("/") && expanded().has(dir);
    switch (e.key) {
      case "ArrowDown":
      case "j":
        move(list[index + 1] ?? path);
        break;
      case "ArrowUp":
      case "k":
        move(list[index - 1] ?? path);
        break;
      case "Home":
      case "g":
        move(list[0] ?? "");
        break;
      case "End":
      case "G":
        move(list.at(-1) ?? "");
        break;
      case "ArrowLeft":
      case "h":
        if (opened) activate(path);
        else if (parent(dir)) move(parent(dir) + "/");
        break;
      case "ArrowRight":
      case "l":
        if (opened) {
          if (list[index + 1]?.startsWith(path)) move(list[index + 1]);
        } else activate(path);
        break;
      case "Enter":
      case "o":
        activate(path);
        break;
      case "Escape":
        p.focusBuffer();
        break;
      case "q":
        p.hide();
        break;
      case "R":
        refresh();
        break;
      case "/":
        p.find();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }
  return (
    <aside class="file-browser" classList={{ hidden: !p.visible }} aria-label="File explorer">
      <div class="tree-tools">
        <strong>Files</strong>
        <span class="grow" />
        <button class="icon-btn small" aria-label="Find files" title="Find files · Space S F" onClick={p.find}>
          <Icon name="search" size={14} />
        </button>
        <button class="icon-btn small" title="Refresh · R" aria-label="Refresh files" onClick={refresh}>
          <Icon name="refresh" size={14} />
        </button>
        <button class="icon-btn small" title="Hide files · Space E" aria-label="Hide files" onClick={p.hide}>
          <Icon name="x" size={14} />
        </button>
      </div>
      <Show when={error()}>
        <div role="alert" class="notice bad">
          {error()}
        </div>
      </Show>
      <div role="tree" aria-label="Files" ref={tree} tabindex="-1" onKeyDown={key}>
        <For each={rows()} fallback={<span class="hint">{pending().size ? "Loading…" : "Empty folder"}</span>}>
          {(path) => {
            const dir = path.endsWith("/"),
              name = dir ? path.slice(0, -1) : path;
            const level = name.split("/").length;
            return (
              <button
                role="treeitem"
                aria-level={level}
                aria-expanded={dir ? expanded().has(name) : undefined}
                aria-selected={path === p.current}
                tabindex={cursor() === path ? 0 : -1}
                title={name}
                draggable={!dir}
                onDragStart={(e) => {
                  if (!dir) setReferenceDrag(e.dataTransfer, { kind: "file", label: name.split("/").at(-1) ?? name, value: name });
                }}
                style={{ "padding-left": 6 + 14 * (level - 1) + "px" }}
                onFocus={() => setCursor(path)}
                onClick={() => activate(path)}
              >
                <Show when={dir} fallback={<span class="tree-indent" />}>
                  <Icon name={expanded().has(name) ? "chev-d" : "chev-r"} size={12} />
                </Show>
                <Icon name={dir ? "folder" : "doc"} size={14} />
                <span>{name.split("/").at(-1)}</span>
              </button>
            );
          }}
        </For>
      </div>
    </aside>
  );
}

export type PickerMode = "files" | "buffers" | "lines" | "grep" | "recent";
export function EditorPicker(p: {
  id: string;
  initialQuery: string;
  mode: PickerMode;
  paths: string[];
  text: () => string;
  pick: (path: string, line?: number) => void;
  close: () => void;
}) {
  const [query, setQuery] = createSignal(p.initialQuery);
  const [search, setSearch] = createSignal("");
  createEffect(() => {
    const value = query();
    if (p.mode !== "grep") return;
    const timeout = setTimeout(() => setSearch(value), 160);
    onCleanup(() => clearTimeout(timeout));
  });
  const [results] = createResource(
    () => (search().trim() ? search() : false),
    (value) => call("editor.search", { sessionId: p.id, query: value }),
  );
  const [index, setIndex] = createSignal(0);
  let dialog!: HTMLDialogElement;
  const [files] = createResource(
    () => (p.mode === "files" ? p.id : false),
    async (sessionId) =>
      (await call("composer.paths", { sessionId, path: "" })).filter((f) => !f.directory).map((f) => f.name),
  );
  const source = createMemo(() =>
    p.mode === "buffers" || p.mode === "recent"
      ? p.paths
      : p.mode === "lines"
        ? p.text().split(/\r?\n/)
        : files.error
          ? []
          : (files() ?? []),
  );
  const hits = createMemo(() => {
    if (p.mode === "grep") {
      if (!query().trim() || query() !== search() || results.loading || results.error) return [];
      return (results() ?? []).map((r) => ({
        name: r.path,
        line: r.line,
        label: r.path + ":" + r.line + "   " + r.text,
      }));
    }
    const words = query().toLowerCase().trim().split(/\s+/);
    const list: { name: string; line?: number; label?: string }[] = [];
    for (const [i, name] of source().entries()) {
      const key = name.toLowerCase();
      if (words.every((w) => key.includes(w))) list.push({ name, line: p.mode === "lines" ? i + 1 : undefined });
      if (list.length === 150) break;
    }
    return list;
  });
  function choose(i: number) {
    const hit = hits()[i];
    if (hit) p.pick(hit.name, hit.line);
  }
  const title = {
    files: "Find file",
    buffers: "Switch buffer",
    lines: "Find line",
    recent: "Recent files",
    grep: "Search in files",
  }[p.mode];
  const hint = () =>
    p.mode === "grep" && !query().trim()
      ? "Type to search the working copy"
      : results.loading || files.loading || (p.mode === "grep" && search() !== query())
        ? "Searching…"
        : results.error || files.error
          ? String(results.error || files.error)
          : "No matches";
  onMount(() => dialog.showModal());
  onCleanup(() => dialog.close());
  return (
    <dialog
      ref={dialog}
      class="editor-picker"
      aria-label={title}
      data-escape="self"
      onCancel={p.close}
      onClick={(e) => {
        if (e.target === dialog) p.close();
      }}
    >
      <div>
        <input
          autofocus
          value={query()}
          aria-label={title}
          placeholder={title + "…"}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setIndex(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              choose(index());
              return;
            }
            const delta =
              e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")
                ? 1
                : e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")
                  ? -1
                  : 0;
            if (delta && hits().length) {
              e.preventDefault();
              setIndex((i) => (i + delta + hits().length) % hits().length);
              dialog.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
            }
          }}
        />
        <div role="listbox">
          <For each={hits()} fallback={<p class="hint">{hint()}</p>}>
            {(hit, i) => (
              <button role="option" aria-selected={index() === i()} onClick={() => choose(i())}>
                {hit.label ?? (hit.line ? hit.line + " · " + hit.name : hit.name)}
              </button>
            )}
          </For>
        </div>
      </div>
    </dialog>
  );
}
