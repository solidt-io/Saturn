import { ModelPicker } from "./ModelPicker.tsx";
import { pinBot, pinned, selectedBot, selectBot, refreshPins } from "../botPins.ts";
import { For, Show, createEffect, createResource, createSignal, onCleanup } from "solid-js";
import { botSchedules, newBot, orchestratorName, type Bot, type BotProfile } from "@saturn/protocol";
import { callOn, currentProject, machineOf, openSession, setSt, st, toast } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Icon, PageTitle } from "../ui/Icon.tsx";

export function BotsView() {
  const [host, setHost] = createSignal(selectedBot()?.host ?? machineOf(currentProject()?.id) ?? "");
  createEffect(() => {
    const pin = selectedBot();
    if (pin) { setHost(pin.host); setDraft(undefined); }
  });
  onCleanup(() => selectBot(undefined));
  const [draft, setDraft] = createSignal<BotProfile>();
  const [busy, setBusy] = createSignal(false);
  const projects = () => st.projects.filter((p) => machineOf(p.id) === (host() || null) && p.id !== "wiki");
  const agents = () => (host() ? (st.machines[host()]?.agents ?? []) : st.agents).filter((a) => a.chat && a.installed !== false);
  const [pages] = createResource(
    () => draft() ? {machine:host() || null, revision: st.wikiRev} : false,
    async ({machine}) => (await callOn(machine,"wiki.status",{})).exists ? callOn(machine,"wiki.pages",{}) : [],
  );
  const [tasks, setTasks] = createSignal<Record<string, string>>({});
  const [bots, { refetch }] = createResource(host, async (machine) => ({
    machine,
    list: await callOn(machine || null, "bots.list", {}),
  }));
  const timer = setInterval(() => {
    if (!draft() && !busy() && !document.querySelector(".bot-card :focus")) void refetch();
  }, 30000);
  onCleanup(() => clearInterval(timer));

  async function act(work: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    try {
      await work();
      refreshPins((n) => n + 1);
      await refetch();
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  }
  function create() {
    const project = projects().find((p) => p.id === currentProject()?.id) ?? projects()[0];
    selectBot(undefined);
    setDraft(newBot(project?.id ?? "", agents()[0]?.name ?? ""));
  }
  /** A bot keeps its project, but one that was an orchestrator has none yet. */
  const fixed = () => bots()?.list.some((b) => b.id === draft()?.id && !b.orchestrator);
  const setOrchestrator = (on: boolean) => {
    const d = draft()!;
    const known = projects().some((x) => x.id === d.projectId);
    patch(on ? { orchestrator: true, instructions: d.instructions || "Coordinate work across projects, monitor active threads, and flag decisions that need my input.", name: d.name || orchestratorName } : { orchestrator: false, projectId: known ? d.projectId : (projects()[0]?.id ?? "") });
  };
  const patch = (change: Partial<BotProfile>) => setDraft((d) => d && { ...d, ...change });

  function Card(p: { bot: Bot }) {
    const b = p.bot;
    const key = JSON.stringify([host(), b.id]);
    const task = () => tasks()[key] ?? "";
    const setTask = (value: string) => setTasks((old) => ({ ...old, [key]: value }));
    const latest = () => st.sessions[b.threads[0]];
    const run = () =>
      act(async () => {
        const session = await callOn(host() || null, "bots.run", { id: b.id, task: task() });
        setTask("");
        setSt("sessions", session.id, session);
        openSession(session.id);
      });
    const remove = async () => {
      if (
        await confirmSheet({
          title: "Delete " + b.name + "?",
          body: "Removes the bot, memory and schedule. Existing threads remain.",
          ok: "Delete bot",
          danger: true,
        })
      )
        await act(async () => {
          await callOn(host() || null, "bots.delete", { id: b.id });
          pinBot(host(), b, false);
          selectBot(undefined);
        });
    };
    return (
      <article class="group bot-card">
        <div class="section-head">
          <button
            type="button"
            class="icon-btn"
            classList={{ on: pinned(host(), b.id) }}
            aria-label={"Pin " + b.name + " to sidebar"}
            aria-pressed={pinned(host(), b.id)}
            title={pinned(host(), b.id) ? "Unpin from sidebar" : "Pin to sidebar"}
            onClick={() => pinBot(host(), b, !pinned(host(), b.id))}
          >
            <Icon name="pin" />
          </button>
          <h2 class="grow">{b.name}</h2>
          <button class="btn" disabled={busy()} onClick={() => setDraft(b)}>
            Edit
          </button>
          <button class="btn plain danger" disabled={busy()} onClick={remove}>
            Delete
          </button>
        </div>
        <span class="muted">
          {b.orchestrator ? "Orchestrator · All sessions" : (projects().find((x) => x.id === b.projectId)?.name ?? "Missing project")} · {b.agent} ·{" "}
          {b.model || "Default model"}
        </span>
        <div class="bot-copy">{b.instructions}</div>
        <Show when={b.wikiPage}><div class="hint">LLM Wiki · {b.wikiPage}</div></Show>
        <div class="hint">
          {botSchedules.find((x) => x.hours === b.intervalHours)?.label}
          {b.nextRun ? " · Next " + new Date(b.nextRun).toLocaleString() : ""}
          {b.lastRun ? " · Last " + new Date(b.lastRun).toLocaleString() : ""}
        </div>
        <Show when={b.lastError}>
          <div class="error-text">{b.lastError}</div>
        </Show>
        <textarea
          aria-label={"Task for " + b.name}
          rows={3}
          value={task()}
          onInput={(e) => setTask(e.currentTarget.value)}
          placeholder={b.task || "Give this bot a task…"}
        />
        <div class="section-head">
          <Show when={latest()}>
            <button class="linkish" onClick={() => openSession(b.threads[0])}>
              Open latest thread
            </button>
          </Show>
          <button
            class="btn primary"
            disabled={busy() || !(task().trim() || b.task.trim()) || latest()?.status === "running"}
            onClick={run}
          >
            {latest()?.status === "running" ? "Working…" : "Run bot"}
          </button>
        </div>
      </article>
    );
  }

  return (
    <div class="page">
      <div class="page-head">
        <div>
          <PageTitle icon="sparkle">Bots</PageTitle>
          <Show when={selectedBot()}>
            <button class="linkish" onClick={() => selectBot(undefined)}>
              Show all bots
            </button>
          </Show>
          <p class="page-sub">A bot works in one project with its own instructions and memory. An orchestrator works across all your sessions.</p>
        </div>
        <select
          aria-label="Bot machine"
          disabled={busy() || !!draft()}
          value={host()}
          onChange={(e) => {
            selectBot(undefined);
            setHost(e.currentTarget.value);
          }}
        >
          <option value="">{st.hello?.machine ?? "This machine"}</option>
          <For each={Object.keys(st.machines)}>{(m) => <option value={m}>{m}</option>}</For>
        </select>
        <Show when={!draft()}>
          <button class="btn primary" disabled={busy() || !agents().length} onClick={create}>
            New bot
          </button>
        </Show>
      </div>
      <Show when={!agents().length}>
        <p class="muted">Install a chat agent on this machine to create a bot.</p>
      </Show>
      <Show
        when={draft()}
        fallback={
          <Show when={!bots.error} fallback={<div class="error-text">{String(bots.error)}</div>}>
            <div class="groups bot-grid">
              <For
                each={bots()?.machine === host() ? bots()?.list.filter((b) => !selectedBot() || selectedBot()?.id === b.id) : []}
                fallback={<p class="muted">{bots.loading ? "Loading…" : "No bots on this machine yet."}</p>}
              >
                {(bot) => <Card bot={bot} />}
              </For>
            </div>
          </Show>
        }
      >
        {(d) => (
          <form
            class="group bot-form"
            onSubmit={(e) => {
              e.preventDefault();
              void act(async () => {
                const saved = await callOn(host() || null, "bots.save", d());
                if (pinned(host(), saved.id) || (saved.orchestrator && !d().id)) pinBot(host(), saved, true);
                setDraft(undefined);
              });
            }}
          >
            <h2>{d().id ? "Edit bot" : "New bot"}</h2>
            <label>
              Name
              <input required value={d().name} placeholder="Release reviewer" onInput={(e) => patch({ name: e.currentTarget.value })} />
            </label>
            <label class="bot-check">
              <input type="checkbox" checked={!!d().orchestrator} disabled={!projects().length && d().orchestrator} onChange={(e) => setOrchestrator(e.currentTarget.checked)} />
              Orchestrator for all sessions
            </label>
            <Show when={d().orchestrator}>
              <p class="hint">
                Can read every chat on this machine and, when it is a Hub, on all machines it connects to. It can start and stop chats,
                send messages and answer approvals after you confirm each action in its thread.
              </p>
            </Show>
            <Show when={!d().orchestrator}>
              <label>
                Project
                <select required disabled={fixed()} value={d().projectId} onChange={(e) => patch({ projectId: e.currentTarget.value })}>
                  <For each={projects()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
                </select>
              </label>
            </Show>
            <div>Agent and model
              <ModelPicker agents={agents()} agent={d().agent} model={d().model} effort={null} reasoning={false}
                pickModel={(agent,model) => patch({agent,model})} pickEffort={() => {}} />
            </div>
            <label>
              Instructions
              <textarea required={!d().orchestrator} rows={3} value={d().instructions} onInput={(e) => patch({ instructions: e.currentTarget.value })} />
            </label>
            <label>
              Private notes
              <textarea
                rows={3}
                placeholder="Notes sent with every run. Do not include secrets."
                value={d().memory}
                onInput={(e) => patch({ memory: e.currentTarget.value })}
              />
            </label>
            <label>
              LLM Wiki memory
              <select value={d().wikiPage ?? ""} onChange={e=>patch({wikiPage:e.currentTarget.value || null})}>
                <option value="">No linked page</option>
                <Show when={d().wikiPage && !pages()?.some(page=>page.path===d().wikiPage)}>
                  <option value={d().wikiPage!}>{d().wikiPage}</option>
                </Show>
                <For each={pages() ?? []}>{page=><option value={page.path} selected={page.path===d().wikiPage}>{page.path}</option>}</For>
              </select>
              <small>Each run includes the latest text from this page, up to 24,000 characters.</small>
            </label>
            <label>
              Default task
              <textarea rows={2} required={!!d().intervalHours} value={d().task} onInput={(e) => patch({ task: e.currentTarget.value })} />
            </label>
            <label>
              Schedule
              <select value={d().intervalHours} onChange={(e) => patch({ intervalHours: Number(e.currentTarget.value) })}>
                <For each={botSchedules}>{(s) => <option value={s.hours}>{s.label}</option>}</For>
              </select>
            </label>
            <p class="hint">
              Runs use Ask permissions. Scheduled runs use your agent plan even when this app is closed, while the machine is online.
            </p>
            <div class="section-head">
              <button type="button" class="btn" disabled={busy()} onClick={() => setDraft(undefined)}>
                Cancel
              </button>
              <button class="btn primary" disabled={busy()}>
                Save bot
              </button>
            </div>
          </form>
        )}
      </Show>
    </div>
  );
}
