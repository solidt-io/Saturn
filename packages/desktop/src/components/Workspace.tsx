import { members } from "../workspaceStore.ts";
import { showMenu, type MenuItem } from "../ui/Menu.tsx";
import { Icon } from "../ui/Icon.tsx";
import { pluginPanes } from "../plugins.ts";
import { Mounted } from "./PluginHost.tsx";
import { For, Show, createMemo, createEffect, createSignal, lazy } from "solid-js";
import { st, newShell, openSession } from "../state.ts";
import {
  canAttach,
  attach,
  detach,
  newChatTab,
  splitShell,
  toggleEditor,
  layout,
  visibleLayout,
  focusPane,
  closePane,
  movePane,
  arrange,
  zoom,
  resizePane,
} from "../editors.ts";
import { windowLayout, windows, columns, modes, type Mode } from "../paneLayout.ts";
import { Terminal } from "./Terminal.tsx";
import { Chat } from "./Chat.tsx";
import { WindowBar } from "./WindowBar.tsx";
import { windowMode } from "../windowMode.ts";
import { Welcome } from "./Welcome.tsx";
import { title } from "../keys.ts";
const Editor = lazy(() => import("./Editor.tsx"));
export function Workspace() {
  const all = createMemo(visibleLayout);
  const current = createMemo(() => windowLayout(all()));
  // Mount on first use and keep unsaved buffers through temporary disconnects.
  const [opened, setOpened] = createSignal<string[]>([]);
  createEffect(() => {
    const id = st.active;
    if (id && st.sessions[id] && current().panes.includes("editor")) setOpened((ids) => (ids.includes(id) ? ids : [...ids, id]));
  });
  const keys = () => all().panes;
  const visibleKeys = () => current().panes;
  const single = () => current().zoom || current().mode === "tabs";
  const two = () => !single() && visibleKeys().length === 2;
  const vertical = () => current().mode === "rows";
  const list = createMemo(() =>
    Array.from(
      new Set(st.tabs.flatMap((id) => [id, ...members(id).filter((k) => layout(id).panes.includes(k) || st.sessions[k].view === "chat")])),
    ),
  );
  const key = (id: string) => (id === st.active ? "main" : id);
  const shown = (k: string) => st.view === "terminal" && !!st.active && visibleKeys().includes(k) && (!single() || current().active === k);
  const template = (n: number, axis: boolean) => (two() && axis ? current().ratio + "% 1fr" : "repeat(" + n + ",minmax(0,1fr))");
  const pos = (k: string) => {
    const i = visibleKeys().indexOf(k),
      n = columns(current());
    if (single()) return "1 / 1 / -1 / -1";
    if (i < 0) return "auto";
    const cell = Math.floor(i / n) + 1 + " / " + ((i % n) + 1);
    return i === visibleKeys().length - 1 ? cell + " / auto / -1" : cell;
  };
  const label = (k: string) => {
    if (k === "main") return st.sessions[st.active ?? ""]?.view === "chat" ? "Main chat" : "Terminal";
    if (k === "editor") return "Editor";
    if (k.startsWith("plugin:")) return pluginPanes().find((p) => p.key === k)?.title ?? "Plugin";
    if (st.sessions[k]?.kind !== "shell") return st.sessions[k]?.title ?? "Chat";
    if (st.sessions[k].title && !/^shell$|^terminal$/i.test(st.sessions[k].title)) return st.sessions[k].title;
    return (
      "Terminal " +
      (keys()
        .filter((x) => st.sessions[x]?.kind === "shell")
        .indexOf(k) +
        1)
    );
  };
  const paneIcon = (k: string) => {
    if (k === "editor") return "pencil";
    if (k.startsWith("plugin:")) return "doc";
    return st.sessions[k === "main" ? st.active! : k]?.view === "chat" ? "chat" : "terminal";
  };
  const tabMenu = (anchor: HTMLElement) => {
    const root = st.active;
    if (!root) return;
    const items: MenuItem[] = [
      { label: st.sessions[root].view === "chat" ? "New side chat" : "New chat tab", run: () => newChatTab(root) },
      { label: "New terminal tab", hint: title("", "shell.new"), run: () => void splitShell(true) },
      { label: "Split terminal", run: () => void splitShell() },
      {
        label: keys().includes("editor") ? "Focus editor" : "Open editor",
        run: () => (keys().includes("editor") ? focusPane("editor") : toggleEditor()),
      },
      { label: "New standalone terminal", run: () => void newShell(st.sessions[root].projectId) },
    ];
    for (const id of members(root)) {
      const session = st.sessions[id];
      items.push(
        "sep",
        { label: (keys().includes(id) ? "Focus · " : "Show · ") + session.title, run: () => openSession(id) },
        { label: (session.view==="chat" && !session.parentId ? "Move to Threads · " : "Detach · ") + session.title, run: () => detach(root, id) },
      );
    }
    const available = Object.values(st.sessions).filter((s) => canAttach(root, s.id) && (s.kind === "agent" || s.status !== "exited"));
    if (available.length) items.push("sep");
    for (const s of available) items.push({ label: "Attach · " + s.title, hint: s.branch ?? s.kind, run: () => attach(root, s.id) });
    showMenu(anchor, items, "Session tabs");
  };
  let grid!: HTMLDivElement;
  return (
    <div class="workspace-stack" classList={{ "window-mode": windowMode() }}>
      <Show when={windowMode()}>
        <WindowBar />
      </Show>
      <Show when={st.active && st.sessions[st.active]}>
        <div class="pane-controls" role="toolbar" aria-label="Session panes">
          <For each={keys()}>
            {(k) => (
              <div
                class="pane-chip"
                data-pane-id={k}
                classList={{ selected: k === current().active }}
                draggable
                onDragStart={(e) => e.dataTransfer?.setData("application/x-saturn-pane", k)}
                onDragOver={(e) => e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  const from = e.dataTransfer?.getData("application/x-saturn-pane");
                  if (from && keys().includes(from)) movePane(from, k);
                }}
              >
                <button
                  title={st.sessions[k === "main" ? st.active! : k]?.title ?? label(k)}
                  aria-label={"Focus " + label(k)}
                  aria-pressed={k === current().active}
                  onClick={() => focusPane(k)}
                >
                  <Icon name={paneIcon(k)} size={14} />
                  <Show when={all().mode === "tabs"}><small>{windows(all()).findIndex(g=>g.panes.includes(k))+1}</small></Show>
                  <span>{label(k)}</span>
                </button>
                <Show when={k !== "main"}>
                  <button
                    aria-label={"Hide " + label(k)}
                    title={k.startsWith("plugin:") ? "Close plugin pane" : "Hide pane and keep it open in the background"}
                    onClick={() => closePane(k)}
                  >
                    ×
                  </button>
                </Show>
              </div>
            )}
          </For>
          <button
            class="add-pane"
            aria-label="Add or manage tabs"
            title="Add or manage tabs"
            aria-haspopup="menu"
            onClick={(e) => tabMenu(e.currentTarget)}
          >
            <Icon name="plus" size={15} />
          </button>
          <Show when={keys().length === 1 && st.sessions[st.active!]?.view === "chat"}>
            <button class="side-chat-new" onClick={() => newChatTab(st.active!)}>Side chat</button>
          </Show>
          <Show when={current().active !== "main" && st.sessions[current().active]?.view==="chat" && !st.sessions[current().active]?.parentId}>
            <button onClick={()=>detach(st.active!,current().active)}>Move to Threads</button>
          </Show>
          <span class="grow" />
          <select aria-label="Pane layout" value={all().mode} onChange={(e) => arrange(e.currentTarget.value as Mode)}>
            <For each={modes}>{(m) => <option value={m}>{m[0].toUpperCase() + m.slice(1)}</option>}</For>
          </select>
          <Show when={keys().length > 1 && current().mode !== "tabs"}>
            <button title={title("Toggle zoom", "pane.zoom")} onClick={zoom}>
              {current().zoom ? "Restore" : "Zoom"}
            </button>
          </Show>
        </div>
      </Show>
      <div
        ref={grid}
        class="terms pane-grid"
        classList={{ split: !single() && keys().length > 1 }}
        style={{
          "grid-template-columns": template(columns(current()), !vertical()),
          "grid-template-rows": template(Math.ceil(visibleKeys().length / columns(current())), vertical()),
        }}
      >
        <For each={list()}>
          {(id) => {
            const k = () => key(id),
              visible = () => shown(k()),
              active = () => current().active === k() && visible();
            return (
              <div
                class="workspace-pane"
                classList={{ hidden: !visible(), current: active() }}
                style={{ "grid-area": pos(k()) }}
                onFocusIn={() => focusPane(k(), false)}
                onPointerDown={() => focusPane(k(), false)}
              >
                <Show when={visible() && !single() && keys().length > 1}>
                  <div class="pane-caption" title="Double-click to zoom" onDblClick={zoom}>
                    <Icon name={paneIcon(k())} size={13} />
                    <span>{label(k())}</span>
                    <Show when={k() !== "main" && st.sessions[id]?.view === "chat"}>Side chat</Show>
                  </div>
                </Show>
                <Show when={st.sessions[id]?.view === "chat"} fallback={<Terminal id={id} visible={visible()} focused={active()} />}>
                  <Chat id={id} visible={visible()} focused={active()} />
                </Show>
              </div>
            );
          }}
        </For>
        <For each={opened()}>
          {(id) => {
            const visible = () => id === st.active && shown("editor"),
              active = () => current().active === "editor" && visible();
            return (
              <div
                class="workspace-pane"
                classList={{ hidden: !visible(), current: active() }}
                style={{ "grid-area": pos("editor") }}
                onFocusIn={() => focusPane("editor", false)}
                onPointerDown={() => focusPane("editor", false)}
              >
                <Editor id={id} visible={visible()} focused={active()} />
              </div>
            );
          }}
        </For>
        <For each={pluginPanes()}>
          {(pane) => (
            <For each={st.tabs.filter((id) => st.sessions[id] && layout(id).panes.includes(pane.key))}>
              {(id) => {
                const visible = () => id === st.active && shown(pane.key);
                return (
                  <div
                    class="workspace-pane"
                    classList={{ hidden: !visible(), current: visible() && current().active === pane.key }}
                    style={{ "grid-area": pos(pane.key) }}
                    onFocusIn={() => focusPane(pane.key, false)}
                    onPointerDown={() => focusPane(pane.key, false)}
                  >
                    <Mounted owner={pane.owner} class="plugin-pane" mount={(el) => pane.mount(el, id)} />
                  </div>
                );
              }}
            </For>
          )}
        </For>
        <Show when={two()}>
          <div
            role="separator"
            aria-label="Resize panes"
            tabindex="0"
            aria-valuemin={20}
            aria-valuemax={80}
            aria-valuenow={Math.round(current().ratio)}
            onKeyDown={(e) => {
              const keys = vertical() ? ["ArrowUp", "ArrowDown"] : ["ArrowLeft", "ArrowRight"];
              if (e.altKey || e.ctrlKey || e.metaKey || !keys.includes(e.key)) return;
              e.preventDefault();
              resizePane(current().ratio + (e.key === keys[0] ? -5 : 5));
            }}
            aria-orientation={vertical() ? "horizontal" : "vertical"}
            class="pane-divider"
            classList={{ horizontal: vertical() }}
            style={vertical() ? { top: current().ratio + "%" } : { left: current().ratio + "%" }}
            onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
            onPointerMove={(e) => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              const r = grid.getBoundingClientRect();
              resizePane(100 * (vertical() ? (e.clientY - r.top) / r.height : (e.clientX - r.left) / r.width));
            }}
            onDblClick={() => resizePane(50)}
          />
        </Show>
        <Show when={st.view === "terminal" && !st.tabs.length && st.conn === "open"}>
          <Welcome />
        </Show>
      </div>
    </div>
  );
}
