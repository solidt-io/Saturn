import { For, Show, createEffect, createSignal, on, onMount } from "solid-js";
import type { Session, SessionHit } from "@saturn/protocol";
import { attempt, call, continueFrom, openInEditor, reopen, st } from "../state.ts";
import { ago, marked, shortPath } from "../format.ts";
import { kindLabel, statusDot } from "./Sidebar.tsx";
import { machineIcon } from "../machines.ts";

function state(s: Session): { label: string; dot: string } {
  if (s.settledAt) return { label: "Settled", dot: "dot-off" };
  if (s.archived) return { label: "Archived", dot: "dot-off" };
  if (s.status === "exited") return { label: "Stopped", dot: statusDot(s) };
  return { label: s.status === "running" ? "Working" : "Idle", dot: statusDot(s) };
}

function Hit(p: { hit: SessionHit }) {
  const s = () => p.hit.session;
  const project = () => st.projects.find((x) => x.id === s().projectId);
  const badge = () => state(s());
  return (
    <div class="hit">
      <span class="srow-ic" aria-hidden="true">
        {machineIcon(st.hello?.machine)}
        <span class={`dot ${badge().dot}`} />
      </span>
      <div class="hit-main">
        <div class="hit-title">
          <span class="hit-name">{s().title}</span>
          <span class="hit-age">{ago(s().lastActivity)}</span>
        </div>
        <div class="session-meta">{[badge().label, project()?.name ?? "removed project", s().branch, kindLabel(s())].filter(Boolean).join(" · ")}</div>
        <Show
          when={
            p.hit.snippet &&
            marked(p.hit.snippet)
              .map((m) => m.text)
              .join("") !== s().title
          }
        >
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
          <button class="btn small" onClick={() => continueFrom(s())} title="New session with the summary attached">
            Continue
          </button>
          <button class="btn small" onClick={() => void openInEditor(s().id, s().summaryPath!, null)}>
            Summary
          </button>
        </Show>
        <button class="btn small" onClick={() => void reopen(s())} disabled={!project()}>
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
  createEffect(
    on(
      () => Object.keys(st.sessions).length,
      () => void load(),
      { defer: true },
    ),
  );
  onMount(() => requestAnimationFrame(() => input.focus()));

  return (
    <div class="page">
      <div class="page-head">
        <div>
          <h1>Sessions</h1>
          <p class="page-sub">Live, archived and settled. Searches titles, prompts and settle summaries.</p>
        </div>
      </div>
      <div class="field-row">
        <input
          ref={input}
          class="grow"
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
