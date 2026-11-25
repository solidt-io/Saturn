import { For, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import type { Session, TestRun } from "@saturn/protocol";
import {
  attempt,
  call,
  closeTab,
  loadServices,
  loadSessionInfo,
  openInEditor,
  runCommand,
  runTest,
  setSt,
  st,
  toast,
} from "../state.ts";
import { ago, agoText, duration, shortPath } from "../format.ts";
import { mem, setPickService, stateDot } from "./ServicesView.tsx";

function Services(p: { session: Session }) {
  const sv = () => st.services[p.session.cwd];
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
      <section>
        <div class="section-head">
          <h2>Services</h2>
          <button class="linkish small" onClick={() => open(null)} title="Ctrl+Shift+D">
            Open
          </button>
        </div>
        <div class="commands">
          <For each={sv()!.services}>
            {(s) => (
              <button class="command" onClick={() => open(s.name)}>
                <span>
                  <span class={`dot ${stateDot(s)}`} aria-hidden="true" /> {s.name}
                </span>
                <Show when={s.errors} fallback={<span class="muted mono">{s.state === "running" ? [s.ports[0], mem(s.mem)].filter(Boolean).join(" · ") : s.state}</span>}>
                  <span class="svc-errors">{s.errors} errors</span>
                </Show>
              </button>
            )}
          </For>
        </div>
        <Show when={sv()!.error}>
          <div class="error-text">{sv()!.error}</div>
        </Show>
      </section>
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
  const [editing, setEditing] = createSignal(false);
  let input!: HTMLInputElement;
  const cfg = () => st.repoCfg[p.session.id];
  const runs = () => st.runs[p.session.id] ?? [];

  const rename = async (title: string) => {
    setEditing(false);
    if (title.trim() && title !== p.session.title) await attempt(call("sessions.rename", { id: p.session.id, title }));
  };

  const suggest = async () => {
    const r = await attempt(call("config.suggest", { projectId: p.session.projectId, repo: p.session.repo }));
    if (r) setSt("suggest", { projectId: p.session.projectId, repo: p.session.repo, path: r.path, content: r.content });
  };

  return (
    <aside class="inspector" aria-label="This session">
      <section>
        <div class="section-head">
          <h2>This session</h2>
          <span class={`status status-${p.session.status}`}>{p.session.status}</span>
        </div>
        <Show
          when={editing()}
          fallback={
            <button
              class="title-btn"
              onClick={() => {
                setEditing(true);
                input.focus();
                input.select();
              }}
              title="Rename"
            >
              {p.session.title}
            </button>
          }
        >
          <span />
        </Show>
        <input
          ref={input}
          classList={{ "title-input": true, hidden: !editing() }}
          value={p.session.title}
          aria-label="Session title"
          onKeyDown={(e) => {
            if (e.key === "Enter") void rename(e.currentTarget.value);
            if (e.key === "Escape") setEditing(false);
          }}
          onBlur={(e) => void rename(e.currentTarget.value)}
        />
        <dl class="facts">
          <dt>where</dt>
          <dd title={p.session.cwd}>{shortPath(p.session.cwd, st.hello?.home)}</dd>
          <Show when={p.session.branch}>
            <dt>branch</dt>
            <dd>{p.session.branch}</dd>
          </Show>
          <Show when={p.session.kind === "agent"}>
            <dt>agent</dt>
            <dd>{[p.session.agent, p.session.model].filter(Boolean).join(" · ")}</dd>
          </Show>
          <dt>started</dt>
          <dd>{agoText(p.session.createdAt)}</dd>
        </dl>
        <div class="row-actions">
          <Show
            when={p.session.status === "exited"}
            fallback={
              <button class="btn" onClick={() => void attempt(call("sessions.kill", { id: p.session.id }))}>
                Stop
              </button>
            }
          >
            <button class="btn" onClick={() => void attempt(call("sessions.restart", { id: p.session.id }))}>
              Restart
            </button>
          </Show>
          <button
            class="btn"
            onClick={async () => {
              const ok = await attempt(call("sessions.archive", { id: p.session.id, archived: true }));
              if (ok) {
                closeTab(p.session.id);
                toast("Archived. Find it under Sessions.");
              }
            }}
          >
            Archive
          </button>
          <button class="btn" onClick={() => setSt("settle", p.session.id)} title="Write a summary to the project wiki and archive">
            Settle
          </button>
        </div>
      </section>

      <section>
        <div class="section-head">
          <h2>Tests</h2>
          <button class="icon-btn small" onClick={() => void loadSessionInfo(p.session.id)} title="Reload saturn.toml">
            ↻
          </button>
        </div>
        <Show
          when={cfg()?.tests.length}
          fallback={
            <div class="hint">
              No tests in saturn.toml.{" "}
              <button class="linkish" onClick={() => void suggest()}>
                Suggest one
              </button>
            </div>
          }
        >
          <div class="chips">
            <For each={cfg()!.tests}>
              {(t) => (
                <button class="chip" onClick={() => void runTest(p.session.id, t.name)} title={t.run}>
                  ▶ {t.name}
                </button>
              )}
            </For>
          </div>
        </Show>
        <div class="runs">
          <For each={runs()}>{(r) => <RunItem run={r} session={p.session} />}</For>
        </div>
      </section>

      <Services session={p.session} />

      <section>
        <div class="section-head">
          <h2>Commands</h2>
          <span class="muted small">{cfg()?.hasConfig ? "saturn.toml" : "detected"}</span>
        </div>
        <Show when={cfg()?.commands.length} fallback={<div class="hint">No commands found.</div>}>
          <div class="commands">
            <For each={cfg()!.commands.slice(0, 30)}>
              {(c) => (
                <button class="command" onClick={() => void runCommand(p.session.id, c.name)} title={c.run}>
                  <span>{c.name}</span>
                  <span class="muted mono">{c.run}</span>
                </button>
              )}
            </For>
          </div>
        </Show>
        <Show when={cfg() && !cfg()!.hasConfig}>
          <button class="linkish" onClick={() => void suggest()}>
            Suggest a saturn.toml for this repo
          </button>
        </Show>
        <Show when={cfg()?.errors.length}>
          <For each={cfg()!.errors}>{(e) => <div class="error-text">{e}</div>}</For>
        </Show>
      </section>
    </aside>
  );
}
