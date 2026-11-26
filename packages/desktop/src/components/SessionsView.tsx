import { For, Show, createEffect, createSignal, on, onMount } from "solid-js";
import type { Session, SessionHit } from "@saturn/protocol";
import { attempt, call, continueFrom, openInEditor, reopen, st } from "../state.ts";
import { ago, marked, shortPath } from "../format.ts";

function state(s: Session): { label: string; cls: string } {
  if (s.settledAt) return { label: "settled", cls: "badge-settled" };
  if (s.archived) return { label: "archived", cls: "badge-off" };
  if (s.status === "exited") return { label: "stopped", cls: "badge-off" };
  return { label: s.status, cls: s.status === "running" ? "badge-busy" : "badge-ok" };
}

function Hit(p: { hit: SessionHit }) {
  const s = () => p.hit.session;
  const project = () => st.projects.find((x) => x.id === s().projectId);
  const badge = () => state(s());
  return (
    <div class="hit">
      <div class="hit-main">
        <div class="hit-title">
          <span class={`badge ${badge().cls}`}>{badge().label}</span>
          <span>{s().title}</span>
        </div>
        <div class="session-meta">
          {[project()?.name ?? "removed project", s().branch, s().kind === "agent" ? [s().agent, s().modelLabel ?? s().model].filter(Boolean).join(" ") : s().kind]
            .filter(Boolean)
            .join(" · ")}{" "}
          · {ago(s().lastActivity)}
        </div>
        <Show when={p.hit.snippet && marked(p.hit.snippet).map((m) => m.text).join("") !== s().title}>
          <div class="hit-snippet">
            <For each={marked(p.hit.snippet!.replace(/\s+/g, " "))}>{(m) => (m.hit ? <mark>{m.text}</mark> : <>{m.text}</>)}</For>
          </div>
        </Show>
        <Show when={s().summaryPath}>
          <div class="hit-path mono muted" title={s().summaryPath!}>
            {shortPath(s().summaryPath!, st.hello?.home)}
          </div>
        </Show>
      </div>
      <div class="hit-actions">
        <Show when={s().summaryPath}>
          <button class="btn primary" onClick={() => continueFrom(s())} title="New session with the summary attached">
            Continue
          </button>
          <button class="btn" onClick={() => void openInEditor(s().id, s().summaryPath!, null)}>
            Summary
          </button>
        </Show>
        <button class="btn" onClick={() => void reopen(s())} disabled={!project()}>
          {s().archived ? "Restore" : "Open"}
        </button>
      </div>
    </div>
  );
}

export function SessionsView() {
  const [q, setQ] = createSignal("");
  const [projectId, setProjectId] = createSignal("");
  const [hits, setHits] = createSignal<SessionHit[]>([]);
  const [loading, setLoading] = createSignal(false);
  let input!: HTMLInputElement;
  let seq = 0;

  const load = async () => {
    const n = ++seq;
    setLoading(true);
    const r = await attempt(call("sessions.search", { query: q(), projectId: projectId() || undefined, limit: 200 }));
    if (n !== seq) return;
    setLoading(false);
    if (r) setHits(r);
  };

  let timer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    on([q, projectId], () => {
      clearTimeout(timer);
      timer = setTimeout(() => void load(), 120);
    }),
  );
  createEffect(on(() => Object.keys(st.sessions).length, () => void load(), { defer: true }));
  onMount(() => requestAnimationFrame(() => input.focus()));

  return (
    <div class="page">
      <div class="page-head">
        <h1>Sessions</h1>
        <span class="muted small">Live, archived and settled. Searches titles, prompts and settle summaries.</span>
      </div>
      <div class="field-row">
        <input
          ref={input}
          class="search grow"
          value={q()}
          onInput={(e) => setQ(e.currentTarget.value)}
          placeholder="Search sessions…"
          aria-label="Search sessions"
          spellcheck={false}
        />
        <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)} aria-label="Project">
          <option value="">All projects</option>
          <For each={st.projects}>{(p) => <option value={p.id}>{p.name}</option>}</For>
        </select>
      </div>
      <div class="hits">
        <For each={hits()} fallback={<div class="hint pad">{loading() ? "Searching…" : q() ? "Nothing matches" : "No sessions yet"}</div>}>
          {(h) => <Hit hit={h} />}
        </For>
      </div>
    </div>
  );
}
