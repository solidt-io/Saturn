import { sendSaved } from "./SendToMachine.tsx";
import { For, Show, createEffect, createResource, createSignal, on, onCleanup, onMount } from "solid-js";
import type { Session, SessionHit } from "@saturn/protocol";
import { call, callOn, continueFrom, homeOf, machineName, machineOf, openInEditor, reopen, setSt, st, toast } from "../state.ts";
import { ago, marked, shortPath } from "../format.ts";
import { kindLabel, MachineIcon, statusDot } from "./Sidebar.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";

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
      <span class="srow-ic" aria-hidden="true" title={machineName(s().id)}>
        <MachineIcon name={machineName(s().id)} />
        <span class={`dot ${badge().dot}`} />
      </span>
      <div class="hit-main">
        <div class="hit-title">
          <span class="hit-name">{s().title}</span>
          <span class="hit-age">{ago(s().lastActivity)}</span>
        </div>
        <div class="session-meta">
          {[badge().label, project()?.name ?? "removed project", s().branch, kindLabel(s())].filter(Boolean).join(" · ")}
        </div>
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
            {shortPath(s().summaryPath!, homeOf(s().id))}
          </div>
        </Show>
      </div>
      <div class="hit-actions">
        <Show when={s().summaryPath}>
          <button class="btn primary small" onClick={() => continueFrom(s())} title="New thread with the summary attached">
            Continue
          </button>
          <button class="btn small" onClick={() => void openInEditor(s().id, s().summaryPath!, null)}>
            Summary
          </button>
        </Show>
        <button
          class="btn small"
          data-result={s().archived ? "restore" : "open"}
          aria-label={`${s().archived ? "Restore" : "Open"} ${s().title}`}
          onClick={() => void reopen(s())}
          disabled={!project()}
        >
          {s().archived ? "Restore" : "Open"}
        </button>
      </div>
    </div>
  );
}

/** Matches stay in each machine's order of relevance, taken in turns; without a query the newest come first. */
function merge(lists: SessionHit[][], ranked: boolean): SessionHit[] {
  if (!ranked) return lists.flat().sort((a, b) => b.session.lastActivity - a.session.lastActivity);
  const out: SessionHit[] = [];
  for (let i = 0; out.length < lists.reduce((n, l) => n + l.length, 0); i++) for (const l of lists) if (l[i]) out.push(l[i]);
  return out;
}

function SavedChats(p: { machine: string; query: string }) {
  const [selected, select] = createSignal("");
  const [entries, { refetch }] = createResource(
    () => p.machine,
    (name) => call("hub.history.list", { name, includeExcluded: true }),
  );
  const [chat] = createResource(
    () => selected() ? { name: p.machine, session: selected() } : undefined,
    (params) => call("hub.history.read", params),
  );
  async function change(session: string, excluded: boolean) {
    const name = p.machine;
    if (
      !(await confirmSheet({
        title: excluded ? "Delete this Hub copy?" : "Resume saving this chat?",
        body: excluded
          ? "The original stays on " + name + ". The Hub will keep the session id to skip future copies on this connection."
          : "The Hub can copy this conversation again when " + name + " is online.",
        ok: excluded ? "Delete and exclude" : "Resume saving",
        danger: excluded,
      }))
    )
      return;
    try {
      await call("hub.history.exclude", { name, session, excluded });
      if (p.machine === name) {
        select("");
        await refetch();
      }
    } catch (e) {
      toast(String(e));
    }
  }
  const filtered = () => entries()?.filter((e) => (e.title || e.id).toLowerCase().includes(p.query.trim().toLowerCase()));
  return (
    <Show
      when={selected()}
      fallback={
        <Show
          when={!entries.error}
          fallback={
            <button class="btn" onClick={() => void refetch()}>
              Retry loading saved chats
            </button>
          }
        >
          <button class="btn small" disabled={entries.loading} onClick={() => void refetch()}>Refresh saved chats</button>
          <For each={filtered()} fallback={<p class="hint pad">{entries.loading ? "Loading…" : "No saved chats found"}</p>}>
            {(entry) => (
              <div class="hit">
                <div class="hit-main">
                  <div class="hit-name">{entry.title || entry.id}</div>
                  <div class="session-meta">
                    {p.machine} · {entry.excluded ? "Excluded from sync" : "Saved " + ago(entry.at)}
                  </div>
                </div>
                <Show
                  when={!entry.excluded}
                  fallback={
                    <button class="btn small" onClick={() => change(entry.id, false)}>
                      Resume saving
                    </button>
                  }
                >
                  <button
                    class="btn small"
                    data-result="read"
                    aria-label={`Read copy of ${entry.title || entry.id}`}
                    onClick={() => select(entry.id)}
                  >
                    Read copy
                  </button>
                </Show>
              </div>
            )}
          </For>
        </Show>
      }
    >
      <button class="btn small" onClick={() => select("")}>
        Back to saved chats
      </button>
      <Show when={!chat.error} fallback={<p class="hint pad">This copy is no longer available.</p>}>
        <Show when={chat()} fallback={<p class="hint pad">Loading…</p>}>
          {(copy) => (
            <article aria-label="Saved conversation" class="saved-chat">
              <p class="session-meta">
                {p.machine} · Read only · Saved {new Date(copy().at).toLocaleString()}
              </p>
              <button class="btn small" onClick={() => sendSaved(p.machine, selected(), copy())}>Send to machine…</button>
              <button class="btn small" onClick={() => change(selected(), true)}>
                Delete Hub copy
              </button>
              <For each={copy().items}>
                {(item) =>
                  (item.kind === "user" || item.kind === "assistant") && (
                    <section>
                      <strong>{item.kind === "user" ? "You" : "Agent"}</strong>
                      <p>{item.text}</p>
                    </section>
                  )
                }
              </For>
            </article>
          )}
        </Show>
      </Show>
    </Show>
  );
}

export function SessionsView(props: { settled?: boolean }) {
  const [source, setSource] = createSignal("");
  const [machines] = createResource(async () => {
    if (props.settled) return [];
    try {
      return (await call("hub.historySetting", {})) ? await call("hub.environments", {}) : [];
    } catch {
      return [];
    }
  });
  const [q, setQ] = createSignal("");
  const [projectId, setProjectId] = createSignal("");
  const [status, setStatus] = createSignal(props.settled ? "Settled" : "All");
  const [hits, setHits] = createSignal<SessionHit[]>([]);
  const filtered = () => status() === "All" ? hits() : hits().filter((h) => state(h.session).label === status());
  const [loading, setLoading] = createSignal(false);
  let input!: HTMLInputElement;
  let results!: HTMLDivElement;
  const navigate = (event: KeyboardEvent) => {
    if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const target = event.target;
    if (target !== input && !(target instanceof HTMLButtonElement && target.dataset.result)) return;
    const choices = Array.from(results.querySelectorAll<HTMLButtonElement>("button[data-result]:enabled"));
    if (!choices.length) return;
    if (event.key === "Enter" && target === input) {
      // Restoring an archived session requires an explicit selection.
      event.preventDefault();
      if (choices[0].dataset.result === "restore") choices[0].focus();
      else choices[0].click();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const down = event.key === "ArrowDown";
    const index = target === input ? (down ? 0 : choices.length - 1) : choices.indexOf(target as HTMLButtonElement) + (down ? 1 : -1);
    (choices[index] ?? input).focus();
  };
  let seq = 0;

  const load = async () => {
    const n = ++seq;
    if (source()) return;
    setLoading(true);
    const pid = projectId() || undefined;
    const on = pid ? [machineOf(pid)] : [null, ...Object.values(st.machines).flatMap((m) => (m.conn === "open" ? [m.name] : []))];
    const lists = await Promise.all(
      on.map((m) =>
        callOn(m, "sessions.search", { query: q(), projectId: pid, limit: 200, settledOnly: status() === "Settled" || undefined }).then(
          (r) => {
            if (m) for (const h of r) setSt("owner", h.session.id, m);
            return r;
          },
          (e: Error) => {
            if (!m) toast(e.message, "error");
            return [];
          },
        ),
      ),
    );
    if (n !== seq) return;
    setLoading(false);
    setHits(merge(lists, !!q().trim()));
  };

  let timer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    on([q, projectId, source, () => status() === "Settled"], () => {
      clearTimeout(timer);
      seq++;
      setHits([]);
      setLoading(!source());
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
  onCleanup(() => {
    clearTimeout(timer);
    seq++;
  });
  onMount(() => requestAnimationFrame(() => input.focus()));

  return (
    <div class="page" onKeyDown={navigate}>
      <div class="page-head">
        <div>
          <h1>{props.settled ? "Settled" : "Thread history"}</h1>
          <p class="page-sub">
            {props.settled
              ? "Continue a thread with its summary attached, or open the summary to review the work."
              : source()
              ? "Read-only Hub copies. Search the first message of each conversation."
              : "Search titles, prompts and summaries across all projects."}
          </p>
        </div>
      </div>
      <div class="field-row">
        <Show when={machines()?.length}>
          <select
            aria-label="Thread source"
            value={source()}
            onChange={(e) => {
              setSource(e.currentTarget.value);
              setQ("");
            }}
          >
            <option value="">All threads</option>
            <For each={machines()}>
              {(m) => (
                <option value={m.name}>
                  Saved · {m.name}
                  {m.online ? "" : " (offline)"}
                </option>
              )}
            </For>
          </select>
        </Show>
        <input
          ref={input}
          class="grow"
          value={q()}
          onInput={(e) => setQ(e.currentTarget.value)}
          placeholder={props.settled ? "Search settled threads…" : "Search threads…"}
          aria-label={props.settled ? "Search settled threads" : "Search thread history"}
          spellcheck={false}
        />
        <Show when={!source()}>
          <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)} aria-label="Project">
            <option value="">All projects</option>
            <For each={st.projects}>{(p) => <option value={p.id}>{machineOf(p.id) ? `${p.name} · ${machineOf(p.id)}` : p.name}</option>}</For>
          </select>
        </Show>
      </div>
      <Show when={!source() && !props.settled}>
        <div class="session-filters" role="group" aria-label="Filter search results by status">
          <For each={["All", "Working", "Idle", "Stopped", "Settled", "Archived"]}>
            {(label) => (
              <button aria-pressed={status() === label} onClick={() => setStatus(label)}>
                {label}
              </button>
            )}
          </For>
        </div>
      </Show>
      <div class="hits" ref={results}>
        <Show
          when={source()}
          keyed
          fallback={
            <For each={filtered()} fallback={<div class="hint pad">{loading() ? "Searching…" : q() || projectId() ? "Nothing matches" : props.settled ? "Use Settle on a project thread to save its summary here." : status() !== "All" ? "Nothing matches" : "No threads yet"}</div>}>
              {(h) => <Hit hit={h} />}
            </For>
          }
        >
          {(machine) => <SavedChats machine={machine} query={q()} />}
        </Show>
      </div>
    </div>
  );
}
