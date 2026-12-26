import { For, Show, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { frameOf, groupLogs } from "@saturn/protocol";
import type { Level, LogEntry, ServiceAction, ServiceInfo, Session } from "@saturn/protocol";
import { activeSession, attempt, call, homeOf, loadServices, machineName, machineOf, openInEditor, openSession, servicesOf, setSt, st } from "../state.ts";
import { machineIcon } from "../machines.ts";
import { gb, shortPath } from "../format.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { Icon, PageTitle } from "../ui/Icon.tsx";

const MAX_LINES = 5000;
const LEVELS: ("all" | Level)[] = ["all", "error", "warn", "info"];

export const [pickService, setPickService] = createSignal<string | null>(null);

export function stateDot(s: ServiceInfo): string {
  if (s.state === "running") return s.health === "unhealthy" ? "dot-bad" : "dot-ok";
  if (s.state === "restarting" || s.state === "dead") return "dot-bad";
  return "dot-off";
}

export function mem(bytes: number | null): string {
  if (bytes === null) return "";
  return bytes >= 1024 ** 3 ? gb(bytes) : `${Math.round(bytes / 1024 ** 2)} MB`;
}

function clock(ms: number | null): string {
  if (!ms) return "";
  const d = new Date(ms);
  return [d.getHours(), d.getMinutes(), d.getSeconds()].map((n) => String(n).padStart(2, "0")).join(":");
}

async function act(session: Session, action: ServiceAction, service?: string): Promise<void> {
  await attempt(call("services.action", { sessionId: session.id, action, service }));
}

function sendToAgent(session: Session, service: string, e: LogEntry): void {
  const fields = e.fields.map(([k, v]) => `${k}=${v}`).join(" ");
  setSt({
    seed: {
      projectId: session.projectId,
      branch: session.branch,
      agent: null,
      model: null,
      prompt: [
        `The ${service} service logged this error:`,
        "",
        "```",
        [e.msg, fields, ...e.stack].filter(Boolean).join("\n"),
        "```",
        "",
        "Find the cause in this repo and fix it. Explain the cause before you change anything.",
      ].join("\n"),
      attachments: [],
    },
    composer: true,
  });
}

function Entry(p: { e: LogEntry; session: Session; service: string; open: boolean; toggle: () => void }) {
  const [all, setAll] = createSignal(false);
  const parsed = createMemo(() => p.e.stack.map((text) => ({ text, frame: frameOf(text) })));
  const ours = () => parsed().filter((x) => x.frame?.ours).length;
  const shown = () => (all() ? parsed() : parsed().filter((x) => x.frame?.ours));
  const fields = () =>
    p.e.fields
      .slice(0, 5)
      .map(([k, v]) => `${k}=${v.length > 40 ? v.slice(0, 39) + "…" : v}`)
      .join(" · ");
  return (
    <div classList={{ "log-entry": true, [`lv-${p.e.level ?? "none"}`]: true, open: p.open }}>
      <button class="log-row" onClick={() => p.toggle()} aria-expanded={p.open}>
        <span class="log-time mono">{clock(p.e.time)}</span>
        <span class="log-level mono">{p.e.level ? p.e.level.toUpperCase() : ""}</span>
        <span class="log-msg">{p.e.msg || p.e.raw}</span>
        <Show when={fields()}>
          <span class="log-fields mono">{fields()}</span>
        </Show>
        <Show when={p.e.stack.length}>
          <span class="badge">stack</span>
        </Show>
      </button>
      <Show when={p.open}>
        <div class="log-detail">
          <Show when={p.e.json} fallback={<pre class="log-json">{p.e.raw}</pre>}>
            <pre class="log-json">{p.e.json}</pre>
          </Show>
          <Show when={p.e.stack.length}>
            <div class="stack">
              <div class="muted small">
                Stack trace · {parsed().filter((x) => x.frame).length} frames, {ours()} in your code
                {!all() && ours() < parsed().length ? " (rest hidden)" : ""}
              </div>
              <For each={shown()}>
                {(x) => (
                  <Show when={x.frame} fallback={<div class="stack-line mono muted">{x.text.trim()}</div>}>
                    <button class="loc stack-line" onClick={() => void openInEditor(p.session.id, x.frame!.file, x.frame!.line)} title="Open in your editor">
                      {x.frame!.file}:{x.frame!.line}
                      {x.frame!.col ? `:${x.frame!.col}` : ""}
                      <Show when={x.frame!.fn}>
                        <span class="muted"> {x.frame!.fn}</span>
                      </Show>
                    </button>
                  </Show>
                )}
              </For>
            </div>
          </Show>
          <div class="row-actions">
            <Show when={p.e.level === "error" || p.e.stack.length}>
              <button class="btn small primary" onClick={() => sendToAgent(p.session, p.service, p.e)}>
                Send to agent
              </button>
            </Show>
            <Show when={p.e.stack.length && ours() < parsed().length}>
              <button class="btn small" onClick={() => setAll(!all())}>
                {all() ? "Only your code" : "Show all frames"}
              </button>
            </Show>
            <button class="btn small" onClick={() => void window.saturnHost?.clipboardWrite(p.e.raw)}>
              Copy
            </button>
          </div>
        </div>
      </Show>
    </div>
  );
}

function Logs(p: { session: Session; service: string }) {
  const [log, setLog] = createStore<{ entries: LogEntry[] }>({ entries: [] });
  const [level, setLevel] = createSignal<"all" | Level>("all");
  const [q, setQ] = createSignal("");
  const [follow, setFollow] = createSignal(true);
  const [open, setOpen] = createSignal<number | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  let lines: string[] = [];
  let offset = 0;
  let cursor: string | null = null;
  let box!: HTMLDivElement;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let alive = true;

  const poll = async (sessionId: string, service: string) => {
    try {
      const r = await call("services.logs", { sessionId, service, since: cursor, tail: 500 });
      if (!alive || service !== p.service) return;
      setError(null);
      const fresh = cursor ? r.lines.filter((l) => l.slice(0, l.indexOf(" ")) > cursor!) : r.lines;
      if (fresh.length) {
        const last = fresh[fresh.length - 1];
        cursor = last.slice(0, last.indexOf(" "));
        lines.push(...fresh);
        if (lines.length > MAX_LINES) {
          const drop = lines.length - MAX_LINES;
          lines = lines.slice(drop);
          offset += drop;
        }
        setLog("entries", reconcile(groupLogs(lines, offset), { key: "id" }));
        if (follow()) requestAnimationFrame(() => (box.scrollTop = box.scrollHeight));
      }
    } catch (e) {
      if (alive) setError((e as Error).message);
    }
    if (alive && service === p.service) timer = setTimeout(() => void poll(sessionId, service), 2000);
  };

  createEffect(
    on([() => p.session.id, () => p.service], ([sid, svc]) => {
      clearTimeout(timer);
      lines = [];
      offset = 0;
      cursor = null;
      setOpen(null);
      setFollow(true);
      setLog("entries", []);
      void poll(sid, svc);
    }),
  );
  onCleanup(() => {
    alive = false;
    clearTimeout(timer);
  });

  const shown = createMemo(() => {
    const text = q().trim().toLowerCase();
    return log.entries.filter((e) => (level() === "all" || e.level === level()) && (!text || e.raw.toLowerCase().includes(text))).slice(-1500);
  });
  const errors = () => log.entries.filter((e) => e.level === "error").length;

  return (
    <div class="logs">
      <div class="logs-bar">
        <Segmented
          label="Level"
          value={level()}
          onChange={setLevel}
          options={LEVELS.map((l) => ({
            id: l,
            label: l === "all" ? "All" : l === "error" ? `Errors${errors() ? ` ${errors()}` : ""}` : l === "warn" ? "Warnings" : "Info",
          }))}
        />
        <input class="grow" value={q()} onInput={(e) => setQ(e.currentTarget.value)} placeholder="Search logs" aria-label="Search logs" spellcheck={false} />
        <button
          classList={{ "icon-btn": true, on: follow() }}
          aria-pressed={follow()}
          aria-label="Follow new lines"
          title={follow() ? "Following new lines" : "Follow new lines"}
          onClick={() => {
            setFollow(!follow());
            if (follow()) box.scrollTop = box.scrollHeight;
          }}
        >
          <Icon name="down" size={15} />
        </button>
      </div>
      <Show when={error()}>
        <div class="notice bad">{error()}</div>
      </Show>
      <div
        class="log-list"
        ref={box}
        onScroll={() => {
          const atEnd = box.scrollHeight - box.scrollTop - box.clientHeight < 24;
          if (atEnd !== follow()) setFollow(atEnd);
        }}
      >
        <For each={shown()} fallback={<div class="hint pad">{log.entries.length ? "No lines match." : "No logs yet."}</div>}>
          {(e) => <Entry e={e} session={p.session} service={p.service} open={open() === e.id} toggle={() => setOpen(open() === e.id ? null : e.id)} />}
        </For>
      </div>
    </div>
  );
}

const projectName = (s: Session) => st.projects.find((p) => p.id === s.projectId)?.name;

/** The checkout to show on a machine: the active session's when it is there, else the newest live one, in the same project if there is one. */
function sessionOn(machine: string | null): Session | null {
  const a = activeSession();
  if (a && machineOf(a.id) === machine) return a;
  const live = Object.values(st.sessions)
    .filter((s) => machineOf(s.id) === machine && s.status !== "exited" && !s.parentId)
    .sort((x, y) => y.lastActivity - x.lastActivity);
  return (a && live.find((s) => projectName(s) === projectName(a))) ?? live[0] ?? null;
}

const HERE = "\u0000here";

export function ServicesView() {
  const [picked, setPicked] = createSignal<string | null>(null);
  const machine = () => {
    const p = picked();
    if (p === null) return machineOf(activeSession()?.id);
    return p === HERE ? null : p;
  };
  const session = () => sessionOn(machine());
  const machines = () => [
    { id: HERE, label: `${machineIcon(st.hello?.machine)} ${st.hello?.machine ?? "This machine"}` },
    ...Object.values(st.machines).map((m) => ({ id: m.name, label: `${machineIcon(m.name)} ${m.name}` })),
  ];
  const sv = () => (session() ? servicesOf(session()!) : undefined);
  const services = () => sv()?.services ?? [];
  const current = createMemo(
    () =>
      services().find((s) => s.name === pickService()) ??
      services().find((s) => s.errors) ??
      services().find((s) => s.state === "running") ??
      services()[0] ??
      null,
  );
  const busy = () => !!sv()?.busy;

  let timer: ReturnType<typeof setInterval> | undefined;
  createEffect(
    on(
      () => session()?.id,
      (id) => {
        clearInterval(timer);
        if (!id) return;
        void loadServices(id);
        timer = setInterval(() => void loadServices(id), 5000);
      },
    ),
  );
  onCleanup(() => clearInterval(timer));

  const shell = async (svc: string) => {
    const s = await attempt(call("services.shell", { sessionId: session()!.id, service: svc }));
    if (s) {
      setSt("sessions", s.id, s);
      openSession(s.id);
    }
  };

  return (
    <div class="page services">
      <div class="page-head">
        <div>
          <PageTitle icon="services">Docker Compose</PageTitle>
          <Show when={session()}>
            <p class="page-sub">
              {projectName(session()!)} · {session()!.branch ?? "no branch"}
            </p>
          </Show>
        </div>
        <Show when={machines().length > 1}>
          <Segmented label="Machine" value={machine() ?? HERE} options={machines()} onChange={setPicked} />
        </Show>
        <Show when={sv()?.compose}>
          <button class="btn" disabled={busy()} onClick={() => void act(session()!, "up")}>
            Up all
          </button>
          <button class="btn" disabled={busy()} onClick={() => void act(session()!, "down")}>
            Down all
          </button>
          <button class="btn" disabled={busy()} onClick={() => void act(session()!, "build")}>
            Rebuild
          </button>
        </Show>
      </div>

      <Show
        when={session()}
        fallback={
          <div class="empty">
            <h2>No checkout</h2>
            <p>
              {picked() !== null
                ? `Nothing is running on ${machine() ?? machineName(null)}. Open a session there first.`
                : "Open a thread to manage Docker Compose in its checkout."}
            </p>
          </div>
        }
      >
        <Show
          when={sv()?.compose}
          fallback={
            <div class="empty">
              <Show when={sv()} fallback={<p>Loading…</p>}>
                <h2>No compose file</h2>
                <p>
                  Saturn looks in {shortPath(session()!.cwd, homeOf(session()!.id))} for compose.yaml or docker-compose.yml, or the file named in saturn.toml:
                </p>
                <pre class="code">{'[services]\ncompose = "ops/compose.dev.yaml"\nports = { API_PORT = 3000, DB_PORT = 5432 }'}</pre>
              </Show>
            </div>
          }
        >
          <div class="svc-body">
            <div class="svc-list">
              <div class="svc-head">
                <div>Compose project {sv()!.project}</div>
                <div class="muted small mono" title={sv()!.compose!}>
                  {sv()!.compose!.startsWith(sv()!.cwd + "/") ? sv()!.compose!.slice(sv()!.cwd.length + 1) : shortPath(sv()!.compose!, homeOf(session()!.id))}
                </div>
              </div>
              <For each={services()}>
                {(s) => (
                  <button classList={{ "svc-row": true, on: current()?.name === s.name }} onClick={() => setPickService(s.name)}>
                    <span class={`dot ${stateDot(s)}`} aria-hidden="true" />
                    <span class="svc-name">{s.name}</span>
                    <span class="muted small">{s.ports.join(" ")}</span>
                    <span class="svc-meta muted">
                      {s.state === "running" ? [s.image, s.cpu !== null ? `cpu ${s.cpu.toFixed(0)}%` : "", mem(s.mem)].filter(Boolean).join(" · ") : s.status}
                    </span>
                    <Show when={s.errors}>
                      <span class="svc-errors">{s.errors === 1 ? "1 error" : `${s.errors} errors`} in 10 min</span>
                    </Show>
                  </button>
                )}
              </For>
              <Show when={sv()!.busy}>
                <div class="muted small">Running {sv()!.busy}…</div>
              </Show>
              <Show when={sv()!.error}>
                <div class="notice bad">{sv()!.error}</div>
              </Show>
              <p class="hint">
                Each checkout gets its own compose project
                <Show when={Object.keys(sv()!.env).length > 1} fallback=".">
                  {" "}
                  and ports (slot {sv()!.slot}):{" "}
                  <span class="mono">
                    {Object.entries(sv()!.env)
                      .filter(([k]) => k !== "SATURN_SLOT")
                      .map(([k, v]) => `${k}=${v}`)
                      .join(" ")}
                  </span>
                </Show>
              </p>
            </div>

            <Show when={current()} fallback={<div class="hint pad">The compose file defines no services.</div>}>
              <div class="svc-detail">
                <div class="repo-head">
                  <div class="grow">
                    <h2 class="repo-title">{current()!.name}</h2>
                    <div class="session-meta">
                      {[current()!.image, current()!.status, current()!.health, current()!.ports.join(" ")].filter(Boolean).join(" · ")}
                    </div>
                  </div>
                  <div class="row-actions">
                    <Show
                      when={current()!.state === "running"}
                      fallback={
                        <button
                          class="btn"
                          disabled={busy()}
                          onClick={() => void act(session()!, current()!.state === "missing" ? "up" : "start", current()!.name)}
                        >
                          Start
                        </button>
                      }
                    >
                      <button class="btn" disabled={busy()} onClick={() => void act(session()!, "restart", current()!.name)}>
                        Restart
                      </button>
                      <button class="btn" disabled={busy()} onClick={() => void act(session()!, "stop", current()!.name)}>
                        Stop
                      </button>
                    </Show>
                    <button
                      class="btn"
                      disabled={current()!.state !== "running"}
                      onClick={() => void shell(current()!.name)}
                      title="Opens a shell inside the container in a new tab"
                    >
                      Shell
                    </button>
                  </div>
                </div>
                <Show when={current()!.state !== "missing"} fallback={<div class="hint">Not created yet. Start it or use Up all.</div>}>
                  <Logs session={session()!} service={current()!.name} />
                </Show>
              </div>
            </Show>
          </div>
        </Show>
      </Show>
    </div>
  );
}
