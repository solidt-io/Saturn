import { For, Show, createMemo, createSignal } from "solid-js";
import type { Session } from "@saturn/protocol";
import { activeSession, addProject, newShell, openSession, setSt, st } from "../state.ts";
import { ago } from "../format.ts";
import { forgeBadge } from "./ForgeView.tsx";
import { boardBadge } from "./BoardView.tsx";
import { keyOf, pretty, title } from "../keys.ts";

function dot(s: Session): string {
  if (s.status === "exited") return s.exitCode === 0 || s.exitCode === null ? "dot-off" : "dot-bad";
  return s.status === "running" ? "dot-busy" : "dot-ok";
}

function kindLabel(s: Session): string {
  if (s.kind === "agent") return [s.agent, s.modelLabel ?? s.model].filter(Boolean).join(" ");
  return s.kind;
}

function SessionRow(p: { s: Session }) {
  return (
    <button classList={{ session: true, on: st.active === p.s.id && st.view === "terminal" }} onClick={() => openSession(p.s.id)}>
      <span class={`dot ${dot(p.s)}`} aria-hidden="true" />
      <span class="session-body">
        <span class="session-title">{p.s.title}</span>
        <span class="session-meta">
          {kindLabel(p.s)}
          <Show when={p.s.branch}> · {p.s.branch}</Show> · {ago(p.s.lastActivity)}
        </span>
      </span>
    </button>
  );
}

function svcErrors(): number {
  const s = activeSession();
  return (s && st.services[s.cwd]?.services.reduce((n, x) => n + x.errors, 0)) || 0;
}

export function Sidebar() {
  const [open, setOpen] = createSignal<Record<string, boolean>>({});
  const toggle = (id: string) => setOpen((o) => ({ ...o, [id]: !o[id] }));
  const live = (id: string) => (byProject().get(id) ?? []).filter((s) => s.status !== "exited" || st.tabs.includes(s.id));
  const stopped = (id: string) => (byProject().get(id) ?? []).filter((s) => s.status === "exited" && !st.tabs.includes(s.id));
  const byProject = createMemo(() => {
    const m = new Map<string, Session[]>();
    for (const s of Object.values(st.sessions)) {
      if (s.parentId && !st.tabs.includes(s.id)) continue;
      const list = m.get(s.projectId) ?? [];
      list.push(s);
      m.set(s.projectId, list);
    }
    for (const list of m.values()) list.sort((a, b) => b.lastActivity - a.lastActivity);
    return m;
  });

  return (
    <nav class="sidebar" aria-label="Projects and sessions">
      <button class="btn primary wide" onClick={() => setSt("composer", true)} title={title("New session", "composer")}>
        <span>New session</span>
        <Show when={keyOf("composer")}>
          <kbd>{pretty(keyOf("composer"))}</kbd>
        </Show>
      </button>
      <div class="navlinks">
        <button classList={{ navlink: true, on: st.view === "terminal" }} onClick={() => setSt("view", "terminal")}>
          Workspace
        </button>
        <button classList={{ navlink: true, on: st.view === "board" }} onClick={() => setSt("view", "board")} title={title("Board", "view.board")}>
          Board
          <Show when={boardBadge()}>
            <span class="count">{boardBadge()}</span>
          </Show>
        </button>
        <button classList={{ navlink: true, on: st.view === "sessions" }} onClick={() => setSt("view", "sessions")} title={title("Sessions", "view.sessions")}>
          Sessions
        </button>
        <button classList={{ navlink: true, on: st.view === "forge" }} onClick={() => setSt("view", "forge")} title={title("Forge", "view.forge")}>
          Forge
          <Show when={forgeBadge()}>
            <span class="count">{forgeBadge()}</span>
          </Show>
        </button>
        <button classList={{ navlink: true, on: st.view === "services" }} onClick={() => setSt("view", "services")} title={title("Services", "view.services")}>
          Services
          <Show when={svcErrors()}>
            <span class="count bad">{svcErrors()}</span>
          </Show>
        </button>
        <button classList={{ navlink: true, on: st.view === "usage" }} onClick={() => setSt("view", "usage")} title={title("Usage", "view.usage")}>
          Usage
        </button>
        <button classList={{ navlink: true, on: st.view === "wiki" }} onClick={() => setSt("view", "wiki")} title={title("Wiki", "view.wiki")}>
          Wiki
        </button>
        <button classList={{ navlink: true, on: st.view === "settings" }} onClick={() => setSt("view", "settings")} title={title("Settings", "view.settings")}>
          Settings
        </button>
      </div>

      <div class="section-head">
        <h2>Projects</h2>
        <button class="icon-btn" onClick={() => void addProject()} title="Add project" aria-label="Add project">
          +
        </button>
      </div>

      <div class="projects">
        <For each={st.projects}>
          {(p) => (
            <div class="project">
              <div class="project-head">
                <button class="project-name" onClick={() => setSt("focusProject", p.id)}>
                  {p.name}
                  <span class="muted"> · {p.repos.length > 1 ? `${p.repos.length} repos` : p.repos[0]?.name}</span>
                </button>
                <button class="icon-btn small" onClick={() => void newShell(p.id)} title="New shell in this project">
                  &gt;_
                </button>
              </div>
              <For each={live(p.id)} fallback={<div class="empty-sessions">{stopped(p.id).length ? "Nothing running" : "No sessions yet"}</div>}>
                {(s) => <SessionRow s={s} />}
              </For>
              <Show when={stopped(p.id).length}>
                <button class="linkish stopped-toggle" onClick={() => toggle(p.id)} aria-expanded={!!open()[p.id]}>
                  {open()[p.id] ? "Hide" : "Show"} {stopped(p.id).length} stopped
                </button>
                <Show when={open()[p.id]}>
                  <For each={stopped(p.id)}>{(s) => <SessionRow s={s} />}</For>
                </Show>
              </Show>
            </div>
          )}
        </For>
        <Show when={!st.projects.length && st.conn === "open"}>
          <div class="hint">Add a folder to start. A project can hold several repos.</div>
        </Show>
      </div>

    </nav>
  );
}
