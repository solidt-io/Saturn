import { For, type JSX, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import type { CommandDef, Session, TestDef, TestRun } from "@saturn/protocol";
import { attempt, call, homeOf, loadServices, loadSessionInfo, openInEditor, runCommand, runTest, servicesOf, setHidden, setSt, st } from "../state.ts";
import { ago, duration, shortPath } from "../format.ts";
import { mem, setPickService, stateDot } from "./ServicesView.tsx";
import { statusDot } from "./Sidebar.tsx";
import { title } from "../keys.ts";
import { Icon } from "../ui/Icon.tsx";

const GROUPS_KEY = "saturn.inspectorGroups";

function storedGroups(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(GROUPS_KEY) ?? "{}") as Record<string, boolean>;
  } catch {
    return {};
  }
}

const [closed, setClosed] = createSignal<Record<string, boolean>>(storedGroups());

function Group(p: { id: string; label: string; aside?: JSX.Element; children: JSX.Element }) {
  const open = () => !closed()[p.id];
  const toggle = () => {
    const next = { ...closed(), [p.id]: open() };
    setClosed(next);
    try {
      localStorage.setItem(GROUPS_KEY, JSON.stringify(next));
    } catch {}
  };
  return (
    <section class="igroup">
      <div class="igroup-head">
        <button class="igroup-toggle" onClick={toggle} aria-expanded={open()}>
          <Icon name={open() ? "chev-d" : "chev-r"} size={12} />
          {p.label}
        </button>
        {p.aside}
      </div>
      <Show when={open()}>
        <div class="igroup-body">{p.children}</div>
      </Show>
    </section>
  );
}

const OWN = new Set(["saturn.toml", "saturn.local.toml"]);

function RunList<T extends CommandDef | TestDef>(p: { kind: "test" | "command"; items: T[]; projectId: string; run(name: string): void; empty: JSX.Element }) {
  const [showHidden, setShowHidden] = createSignal(false);
  const hidden = () => new Set(st.projects.find((x) => x.id === p.projectId)?.hidden ?? []);
  const key = (c: T) => `${p.kind}:${c.name}`;
  const isHidden = (c: T) => !OWN.has(c.source) && hidden().has(key(c));
  const shown = () => p.items.filter((c) => showHidden() || !isHidden(c));
  const count = () => p.items.filter(isHidden).length;
  return (
    <Show when={p.items.length} fallback={p.empty}>
      <div class="runlist">
        <For each={shown()}>
          {(c) => (
            <div classList={{ "run-row": true, dim: isHidden(c) }}>
              <button class="run-btn" onClick={() => p.run(c.name)} title={`${c.run}${c.dir ? ` (in ${c.dir})` : ""}`} aria-label={`Run ${c.name}`}>
                <Icon name="play" size={12} />
              </button>
              <span class="run-label" title={c.run}>
                {c.name}
              </span>
              <Show when={!OWN.has(c.source)}>
                <span class="run-src">{c.source}</span>
                <button
                  class="icon-btn small run-hide"
                  onClick={() => void setHidden(p.projectId, key(c), !isHidden(c))}
                  title={isHidden(c) ? "Show in this project" : "Hide from this project"}
                  aria-label={`${isHidden(c) ? "Show" : "Hide"} ${c.name} in this project`}
                >
                  <Icon name="eyeoff" size={13} />
                </button>
              </Show>
            </div>
          )}
        </For>
      </div>
      <Show when={count()}>
        <button class="hidden-toggle" onClick={() => setShowHidden(!showHidden())}>
          {count()} hidden · {showHidden() ? "Hide" : "Show"}
        </button>
      </Show>
    </Show>
  );
}

function Services(p: { session: Session }) {
  const sv = () => servicesOf(p.session);
  let timer: ReturnType<typeof setInterval> | undefined;
  createEffect(
    on(
      () => p.session.id,
      (id) => {
        clearInterval(timer);
        void loadServices(id);
        timer = setInterval(() => {
          if (st.view === "terminal") void loadServices(id);
        }, 15_000);
      },
    ),
  );
  onCleanup(() => clearInterval(timer));
  const open = (name: string | null) => {
    setPickService(name);
    setSt("view", "services");
  };
  return (
    <Show when={sv()?.compose}>
      <Group
        id="services"
        label="Docker Compose"
        aside={
          <button class="linkish small" onClick={() => open(null)} title={title("Open Docker Compose", "view.services")}>
            Open
          </button>
        }
      >
        <div class="commands">
          <For each={sv()!.services}>
            {(s) => (
              <button class="command" onClick={() => open(s.name)}>
                <span>
                  <span class={`dot ${stateDot(s)}`} aria-hidden="true" /> {s.name}
                </span>
                <Show
                  when={s.errors}
                  fallback={<span class="muted mono">{s.state === "running" ? [s.ports[0], mem(s.mem)].filter(Boolean).join(" · ") : s.state}</span>}
                >
                  <span class="svc-errors">{s.errors} errors</span>
                </Show>
              </button>
            )}
          </For>
        </div>
        <Show when={sv()!.error}>
          <div class="error-text">{sv()!.error}</div>
        </Show>
      </Group>
    </Show>
  );
}

function RunItem(p: { run: TestRun; session: Session }) {
  const [open, setOpen] = createSignal(p.run.status === "failed");
  const icon = () => (p.run.status === "passed" ? "✓" : p.run.status === "running" ? "…" : "✗");
  return (
    <div class={`run run-${p.run.status}`}>
      <button class="run-head" onClick={() => setOpen(!open())} aria-expanded={open()}>
        <span class="run-icon" aria-hidden="true">
          {icon()}
        </span>
        <span class="run-name">{p.run.name}</span>
        <span class="run-counts">
          <Show when={p.run.status !== "running"} fallback="running">
            {p.run.passed} passed
            <Show when={p.run.failed}> · {p.run.failed} failed</Show>
            <Show when={p.run.endedAt}> · {duration(p.run.endedAt! - p.run.startedAt)}</Show>
          </Show>
        </span>
        <span class="muted run-when">{ago(p.run.startedAt)}</span>
      </button>
      <Show when={open()}>
        <div class="failures">
          <For each={p.run.failures}>
            {(f) => (
              <div class="failure">
                <Show when={f.file} fallback={<span class="muted">no location</span>}>
                  <button class="loc" onClick={() => void openInEditor(p.session.id, f.file!, f.line)} title="Open in editor">
                    {f.file}:{f.line ?? 1}
                  </button>
                </Show>
                <Show when={f.name}>
                  <div class="failure-name">{f.name}</div>
                </Show>
                <Show when={f.message}>
                  <div class="failure-msg">{f.message}</div>
                </Show>
              </div>
            )}
          </For>
          <Show when={p.run.status !== "running" && p.run.status !== "passed" && !p.run.failures.length}>
            <pre class="run-output">{p.run.output.split("\n").slice(-30).join("\n")}</pre>
          </Show>
        </div>
      </Show>
    </div>
  );
}

export function Inspector(p: { session: Session }) {
  const cfg = () => st.repoCfg[p.session.id];
  const runs = () => st.runs[p.session.id] ?? [];

  const suggest = async () => {
    const r = await attempt(call("config.suggest", { projectId: p.session.projectId, repo: p.session.repo }));
    if (r) setSt("suggest", { projectId: p.session.projectId, repo: p.session.repo, path: r.path, content: r.content });
  };

  return (
    <aside class="inspector" aria-label="Inspector">
      <Group id="session" label="Session">
        <dl class="facts">
          <dt>Status</dt>
          <dd>
            <span class={`dot ${statusDot(p.session)}`} aria-hidden="true" /> {p.session.status}
          </dd>
          <dt>Folder</dt>
          <dd class="mono" title={p.session.cwd}>
            {shortPath(p.session.cwd, homeOf(p.session.id))}
          </dd>
          <Show when={p.session.branch}>
            <dt>Branch</dt>
            <dd class="mono">{p.session.branch}</dd>
          </Show>
        </dl>
      </Group>

      <Group
        id="tests"
        label="Tests"
        aside={
          <button class="icon-btn small" onClick={() => void loadSessionInfo(p.session.id)} title="Reload scripts" aria-label="Reload scripts">
            <Icon name="refresh" size={13} />
          </button>
        }
      >
        <RunList
          kind="test"
          items={cfg()?.tests ?? []}
          projectId={p.session.projectId}
          run={(n) => void runTest(p.session.id, n)}
          empty={
            <div class="hint">
              No test scripts found.{" "}
              <button class="linkish" onClick={() => void suggest()}>
                Add one
              </button>
            </div>
          }
        />
        <div class="runs">
          <For each={runs()}>{(r) => <RunItem run={r} session={p.session} />}</For>
        </div>
      </Group>

      <Services session={p.session} />

      <Group id="commands" label="Commands">
        <RunList
          kind="command"
          items={cfg()?.commands ?? []}
          projectId={p.session.projectId}
          run={(n) => void runCommand(p.session.id, n)}
          empty={<div class="hint">No commands found.</div>}
        />
        <button class="linkish small edit-config" onClick={() => void suggest()}>
          {cfg()?.hasConfig ? "Edit saturn.toml…" : "Create saturn.toml…"}
        </button>
        <Show when={cfg()?.errors.length}>
          <For each={cfg()!.errors}>{(e) => <div class="error-text">{e}</div>}</For>
        </Show>
      </Group>
    </aside>
  );
}
