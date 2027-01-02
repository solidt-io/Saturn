import { Resources } from "./Resources.tsx";
import { defaultModel } from "../favorites.ts";
import { capacityStatus } from "../capacity.ts";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import type { WorkerTarget, WorkerJob, WorkerEntry, HubEnvironment, Methods } from "@saturn/protocol";
import { callOn, attempt, st, machineOf, openSession, toast } from "../state.ts";

export const [workerParent, setWorkerParent] = createSignal<string>();
export function Workers(p: { parent: string }) {
  const [jobs, setJobs] = createSignal<WorkerJob[]>([]);
  const [readable, setReadable] = createSignal(new Set<string>());
  const [reading, setReading] = createSignal<string>();
  const [report, setReport] = createSignal<Methods["workers.result"]["result"]>();
  async function inspect(job: string) {
    if (reading()) return;
    setReading(job);
    setReport(undefined);
    const response = await attempt(callOn(null, "workers.result", { parent: p.parent, job }));
    if (alive && response && readable().has(job)) setReport(response);
    setReading(undefined);
  }
  function ResultButton(props: { job: string }) {
    return (
      <Show when={readable().has(props.job)}>
        <button class="btn" disabled={!!reading()} onClick={() => inspect(props.job)}>
          {reading() === props.job ? "Checking…" : report()?.job === props.job ? "Refresh result" : "Check result"}
        </button>
      </Show>
    );
  }
  const [queue, setQueue] = createSignal<WorkerEntry[]>([]);
  const [showQueue, setShowQueue] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const [expanded, setExpanded] = createSignal<string>();
  const [loads, setLoads] = createSignal<Record<string, Methods["workers.capacity"]["result"]>>({});
  const [sameCommit, setSameCommit] = createSignal(false);
  const [brief, setBrief] = createSignal("");
  const [destination, setDestination] = createSignal("");
  const [changed, setChanged] = createSignal(false);
  const [targets, setTargets] = createSignal<WorkerTarget[]>([]);
  const [machines, setMachines] = createSignal<HubEnvironment[]>([]);
  const [busy, setBusy] = createSignal(true);
  const close = () => setWorkerParent(undefined);
  let alive = true;
  let generation = 0;
  async function refresh() {
    const seq = ++generation;
    try {
      const [list, entries] = await Promise.all([
        callOn(null, "workers.jobs", { parent: p.parent }),
        callOn(null, "workers.queue", { parent: p.parent }),
      ]);
      if (!alive || seq !== generation) return;
      setReadable(new Set(list.map((j) => j.job)));
      if (!readable().has(report()?.job ?? "")) setReport(undefined);
      setJobs(list.filter((j) => !entries.some((e) => e.job === j.job)));
      setQueue(entries);
      setFailed(false);
    } catch {
      if (alive && seq === generation) setFailed(true);
    }
  }
  onMount(() => {
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      await refresh();
      if (!alive) return;
      for (const m of machines()) {
        if (!m.online || st.machines[m.name]?.conn !== "open") continue;
        void callOn(m.name, "workers.capacity", {}).then(
          (load) => {
            if (alive) setLoads((prev) => ({ ...prev, [m.name]: load }));
          },
          () => { if (alive) setLoads(prev => { const next = { ...prev }; delete next[m.name]; return next; }); },
        );
      }
      timer = setTimeout(poll, 3000);
    }
    void poll();
    onCleanup(() => {
      alive = false;
      clearTimeout(timer);
    });
  });
  async function manage(entry: WorkerEntry, action: "workers.cancel" | "workers.resume" | "workers.dismiss") {
    if (busy()) return;
    setBusy(true);
    await attempt(callOn(null, action, { parent: p.parent, job: entry.job }));
    await refresh();
    setBusy(false);
  }
  async function enqueue() {
    if (busy() || changed() || !brief().trim()) return;
    setBusy(true);
    const result = await attempt(
      callOn(null, "workers.enqueue", { parent: p.parent, prompt: brief(), sameCommit: sameCommit(), machine: destination() || undefined }),
    );
    if (result) setBrief("");
    await refresh();
    setBusy(false);
  }
  onMount(async () => {
    const results = await attempt(Promise.all([callOn(null, "workers.list", { parent: p.parent }), callOn(null, "hub.environments", {})]));
    if (!results) return close();
    setTargets(results[0]);
    setMachines(results[1]);
    setBusy(false);
  });
  function patch(machine: string, change: Partial<WorkerTarget>) {
    setChanged(true);
    setTargets((current) => current.map((t) => (t.machine === machine ? { ...t, ...change } : t)));
  }
  async function save() {
    setBusy(true);
    if (await attempt(callOn(null, "workers.configure", { parent: p.parent, targets: targets() }))) {
      toast(targets().length ? "Personal workers enabled for this chat" : "Remote delegation disabled");
      close();
    }
    setBusy(false);
  }
  return (
    <div
      class="overlay top"
      data-escape="self"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy()) close();
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy()) close();
      }}
    >
      <div class="modal wide" role="dialog" aria-modal="true" aria-label="Personal workers">
        <h2>Personal workers</h2>
        <p>{st.sessions[p.parent]?.title}</p>
        <div class="design-bar">
          <button
            class="btn"
            aria-pressed={!showQueue()}
            onClick={() => {
              setShowQueue(false);
              setReport(undefined);
            }}
          >
            Access
          </button>
          <button
            class="btn"
            aria-pressed={showQueue()}
            onClick={() => {
              setShowQueue(true);
              setReport(undefined);
              void refresh();
            }}
          >
            Queue ({queue().length})
          </button>
        </div>
        <Show when={report()}>
          {(result) => (
            <section class="worker-entry" aria-label="Worker result" aria-live="polite">
              <div class="design-bar">
                <strong>
                  {result().machine} · {result().task.title}
                </strong>
                <span>{result().task.status}</span>
                <span class="grow" />
                <button class="btn" onClick={() => setReport(undefined)}>
                  Hide result
                </button>
              </div>
              <Show when={result().task.checkout}>
                {(info) => (
                  <p>
                    <code>{info().commit}</code> · {info().dirty ? "Uncommitted changes" : "Clean worktree"}
                  </p>
                )}
              </Show>
              <Show when={result().task.result}>{(text) => <p>{text()}</p>}</Show>
            </section>
          )}
        </Show>
        <Show when={failed()}>
          <p role="alert">Could not refresh the worker queue. Reconnecting…</p>
        </Show>
        <Show when={showQueue()}>
          <p class="hint">Queue a brief for the next available worker. After a restart or access change, review paused jobs before resuming them.</p>
          <Show when={targets().length && !changed()} fallback={<p class="hint">Save worker access before adding or resuming jobs.</p>}>
            <textarea
              class="worker-brief"
              aria-label="Task brief"
              placeholder="Describe an independent task…"
              rows={3}
              value={brief()}
              disabled={busy()}
              onInput={(e) => setBrief(e.currentTarget.value)}
            />
            <label>
              <input type="checkbox" checked={sameCommit()} onChange={(e) => setSameCommit(e.currentTarget.checked)} />
              Start from this session’s current commit
            </label>
            <Show when={sameCommit()}>
              <p class="hint">Only machines with that commit can run this job. Uncommitted changes stay here.</p>
            </Show>
            <div class="design-bar">
              <select aria-label="Queue destination" value={destination()} onChange={(e) => setDestination(e.currentTarget.value)}>
                <option value="">Automatic</option>
                <For each={targets()}>{(t) => <option value={t.machine}>{t.machine}</option>}</For>
              </select>
              <span class="grow" />
              <button class="btn primary" disabled={busy() || !brief().trim() || failed()} onClick={enqueue}>
                Queue task
              </button>
            </div>
          </Show>
          <Show when={!queue().length && !failed()}>
            <p class="muted">No queued jobs for this chat.</p>
          </Show>
          <For each={queue()}>
            {(entry) => {
              const available = () => entry.session && machineOf(entry.session) === entry.machine && st.sessions[entry.session];
              return (
                <div class="worker-entry">
                  <div class="design-bar">
                    <strong>{entry.machine ?? "Automatic"}</strong>
                    <Show when={entry.base}>{(hash) => <code title={hash()}>{hash().slice(0, 10)}</code>}</Show>
                    <span class="muted">{entry.state === "check" ? "Check remote session" : entry.state}</span>
                    <span class="grow" />
                    <Show when={entry.state === "paused"}>
                      <button class="btn" disabled={busy() || changed() || !targets().length} onClick={() => manage(entry, "workers.resume")}>
                        Resume
                      </button>
                    </Show>
                    <Show when={entry.state === "paused" || entry.state === "pending"}>
                      <button class="btn" disabled={busy()} onClick={() => manage(entry, "workers.cancel")}>
                        Cancel task
                      </button>
                    </Show>
                    <ResultButton job={entry.job} />
                    <Show when={available()}>
                      <button
                        class="btn"
                        onClick={() => {
                          close();
                          openSession(entry.session!);
                        }}
                      >
                        Open session
                      </button>
                    </Show>
                    <Show when={entry.state === "launched" || entry.state === "check"}>
                      <button class="btn" disabled={busy()} onClick={() => manage(entry, "workers.dismiss")}>
                        Dismiss
                      </button>
                    </Show>
                  </div>
                  <For each={entry.previous}>
                    {(t) => (
                      <p class="hint">
                        {t.machine} · {st.projects.find((pr) => pr.id === t.projectId && machineOf(pr.id) === t.machine)?.name ?? t.projectId} ·{" "}
                        {t.agent} · {t.model || "Default model"}
                      </p>
                    )}
                  </For>
                  <Show when={entry.prompt}>
                    <p>{entry.prompt}</p>
                  </Show>
                  <Show when={entry.state === "check"}>
                    <p role="alert">Launch unconfirmed. Inspect the machine before sending this brief again.</p>
                  </Show>
                  <small class="muted">
                    {available() ? st.sessions[entry.session!].title : entry.job} · {new Date(entry.created).toLocaleString()}
                  </small>
                </div>
              );
            }}
          </For>
        </Show>
        <Show when={!showQueue()}>
          <p class="hint">
            Only select machines signed in with your own accounts. This chat may send prompts and read replies from these workers. Each launch uses
            Ask mode and a new worktree from the remote default branch or the selected commit. Local edits stay here.
          </p>
          <Show when={jobs().length}>
            <div class="worker-jobs" role="region" aria-label="Worker sessions">
              <For each={jobs()}>
                {(j) => {
                  const session = () => machineOf(j.session) === j.machine && st.sessions[j.session];
                  return (
                    <div class="design-bar">
                      <button
                        class="btn"
                        disabled={!session()}
                        title={"Job " + j.job}
                        onClick={() => {
                          if (session()) {
                            close();
                            openSession(j.session);
                          }
                        }}
                      >
                        {j.machine} · {session() ? st.sessions[j.session].title : "Unavailable"} ↗
                      </button>
                      <ResultButton job={j.job} />
                    </div>
                  );
                }}
              </For>
            </div>
          </Show>
          <Show when={!busy() && !machines().length}>
            <p class="hint">Enable Saturn Hub and add your personal machines in Settings → Environments.</p>
          </Show>
          <For each={machines()}>
            {(m) => {
              const name = m.name;
              const target = () => targets().find((t) => t.machine === name);
              const projects = () => st.projects.filter((pr) => machineOf(pr.id) === name);
              const agents = () => st.machines[name]?.agents.filter((a) => a.chat && a.installed !== false) ?? [];
              const models = () => agents().find((a) => a.name === target()?.agent)?.models ?? [];
              return (
                <fieldset disabled={busy()} class="worker-row">
                  <label>
                    <input
                      type="checkbox"
                      checked={!!target()}
                      disabled={!target() && (!m.online || !projects().length || !agents().length)}
                      onChange={(e) => {
                        setChanged(true);
                        if (!e.currentTarget.checked) return setTargets((prev) => prev.filter((t) => t.machine !== name));
                        const agent = agents()[0];
                        setTargets((prev) => [
                          ...prev,
                          { machine: name, projectId: projects()[0].id, agent: agent.name, model: defaultModel(agent) },
                        ]);
                      }}
                    />
                    {name} {!m.online ? "· offline" : !projects().length ? "· no projects" : !agents().length ? "· no chat agents" : ""}
                  </label>
                  <Show when={target() && m.online}>
                    <label>
                      Active chat limit
                      <select
                        aria-label={name + " active chat limit"}
                        value={target()?.limit ?? 4}
                        onChange={(e) => patch(name, { limit: Number(e.currentTarget.value) })}
                      >
                        <For each={Array.from({ length: 32 }, (_, i) => i + 1)}>{(n) => <option value={n}>{n}</option>}</For>
                      </select>
                    </label>
                    <Show when={st.machines[name]?.conn === "open" && loads()[name]}>
                      {(load) => (
                        <span class="hint">
                          <b>{capacityStatus(load(), target()!)}</b> · {load().active} active · CPU {load().cpu == null ? "…" : Math.round(load().cpu!) + "%"} ·{" "}
                          {load().freeMiB == null ? "Memory unknown" : (load().freeMiB! / 1024).toFixed(1) + " GiB available"}
                        </span>
                      )}
                    </Show>
                    <label>
                      Start below CPU
                      <select
                        aria-label={name + " CPU ceiling"}
                        value={target()?.maxCpu ?? 0}
                        onChange={(e) => patch(name, { maxCpu: Number(e.currentTarget.value) || null })}
                      >
                        <option value="0">No limit</option>
                        <For each={[50, 60, 70, 80, 85, 90, 95, 100]}>{(n) => <option value={n}>{n}%</option>}</For>
                      </select>
                    </label>
                    <label>
                      Minimum available memory
                      <select
                        aria-label={name + " available memory"}
                        value={target()?.minFreeMiB ?? 0}
                        onChange={(e) => patch(name, { minFreeMiB: Number(e.currentTarget.value) })}
                      >
                        <option value="0">No minimum</option>
                        <For each={[1, 2, 4, 8, 16, 32, 64]}>{(n) => <option value={n * 1024}>{n} GiB</option>}</For>
                      </select>
                    </label>
                    <button class="btn small" type="button" aria-expanded={expanded() === name}
                      onClick={() => setExpanded(expanded() === name ? undefined : name)}>
                      {expanded() === name ? "Hide resource history" : "Show resource history"}
                    </button>
                    <Show when={expanded() === name}><Resources worker={target()} /></Show>
                    <label>
                      <input
                        type="checkbox"
                        aria-label={name + " follow-ups"}
                        checked={target()?.followups ?? false}
                        onChange={(e) => patch(name, { followups: e.currentTarget.checked })}
                      />
                      Allow this chat to send follow-ups to idle workers on this machine
                    </label>
                    <select
                      aria-label={name + " project"}
                      value={target()?.projectId}
                      onChange={(e) => patch(name, { projectId: e.currentTarget.value })}
                    >
                      <For each={projects()}>{(pr) => <option value={pr.id}>{pr.name}</option>}</For>
                    </select>
                    <select
                      aria-label={name + " agent"}
                      value={target()?.agent}
                      onChange={(e) => {
                        const agent = agents().find((a) => a.name === e.currentTarget.value)!;
                        patch(name, { agent: agent.name, model: defaultModel(agent) });
                      }}
                    >
                      <For each={agents()}>{(a) => <option value={a.name}>{a.name}</option>}</For>
                    </select>
                    <select aria-label={name + " model"} value={target()?.model} onChange={(e) => patch(name, { model: e.currentTarget.value })}>
                      <option value="">Default model</option>
                      <For each={models()}>{(model) => <option value={model}>{model}</option>}</For>
                    </select>
                  </Show>
                </fieldset>
              );
            }}
          </For>
          <p class="hint">
            The limit includes other active chats and pending approvals on each machine. Ask your agent to use worker_start for each task and
            worker_result for replies. Grants expire on Hub restart. Saving changes pauses queued jobs. Running sessions continue. Machines with
            missing measurements wait when a threshold is set.
          </p>
        </Show>
        <div class="design-bar">
          <span class="grow" />
          <button class="btn" disabled={busy()} onClick={close}>
            Close
          </button>
          <Show when={!showQueue()}>
            <button class="btn primary" disabled={busy()} onClick={save}>
              Save access
            </button>
          </Show>
        </div>
      </div>
    </div>
  );
}
