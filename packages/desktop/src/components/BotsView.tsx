import { AgentAvatar } from "./AgentAvatar.tsx";
import { ModelPicker } from "./ModelPicker.tsx";
import { pinBot, pinned, selectedBot, selectBot, refreshPins } from "../botPins.ts";
import { For, Show, createEffect, createResource, createSignal, onCleanup } from "solid-js";
import { botSchedules, newBot, orchestratorName, type Bot, type BotProfile } from "@saturn/protocol";
import { callOn, currentProject, machineOf, openSession, setSt, st, toast } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Icon, PageTitle } from "../ui/Icon.tsx";

const setupTask = "Save your job in your notes and wait for my first assignment. Do not start work yet.";
export function BotsView() {
  const [host, setHost] = createSignal(selectedBot()?.host ?? machineOf(currentProject()?.id) ?? "");
  createEffect(() => {
    const pin = selectedBot();
    if (pin) {
      setHost(pin.host);
      setDraft(undefined);
      if (!pin.id) create();
    }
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
  createEffect(()=>{
    const target=selectedBot();
    if (target?.edit && bots()?.machine===target.host) {
      const match=bots()?.list.find(b=>b.id===target.id);
      if (match) { selectBot({...target,edit:false}); queueMicrotask(()=>setDraft(match)); }
    }
  });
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
    selectBot(undefined);
    setDraft({...newBot("scratch", agents()[0]?.name ?? ""), persistent:true, avatar:Math.floor(Math.random()*6)});
  }
  const fixed = () => bots()?.list.some((b) => b.id === draft()?.id && !b.orchestrator);
  function changeMode(mode:string) {
    const d = draft()!;
    const persistent = mode==="persistent";
    const orchestrator = mode==="orchestrator";
    const project = projects().find(p=>p.id===d.projectId) ?? projects().find(p=>p.id===currentProject()?.id) ?? projects()[0];
    patch({
      persistent, orchestrator,
      projectId:orchestrator ? "" : persistent && !d.id ? "scratch" : project?.id ?? "",
      name:orchestrator ? d.name || orchestratorName : d.name===orchestratorName ? "" : d.name,
      intervalHours:persistent ? d.intervalHours : 0,
    });
  }
  const patch = (change: Partial<BotProfile>) => setDraft((d) => d && { ...d, ...change });

  function Card(p: { bot: Bot }) {
    const b = p.bot;
    const key = JSON.stringify([host(), b.id]);
    const task = () => tasks()[key] ?? "";
    const setTask = (value: string) => setTasks((old) => ({ ...old, [key]: value }));
    const latest = () => st.sessions[b.threads[0]];
    const retry = () => b.persistent && !b.threads.length;
    const run = () =>
      act(async () => {
        const session = await callOn(host() || null, "bots.run", { id: b.id, task: retry()?setupTask:task() });
        setTask("");
        setSt("sessions", session.id, session);
        openSession(session.id);
      });
    const remove = async () => {
      if (
        await confirmSheet({
          title: "Delete " + b.name + "?",
          body: "Removes the agent, memory and schedule. Existing threads remain.",
          ok: "Delete agent",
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
          {b.intervalHours===0.5 ? "Every 30 minutes" : botSchedules.find((x) => x.hours === b.intervalHours)?.label}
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
          placeholder={b.task || "Give this agent a task…"}
        />
        <div class="section-head">
          <Show when={latest()}>
            <button class="linkish" onClick={() => openSession(b.threads[0])}>
              Open latest thread
            </button>
          </Show>
          <button
            class="btn primary"
            disabled={busy() || !(retry() || task().trim() || b.task.trim()) || !!st.live[b.threads[0]]?.busy}
            onClick={run}
          >
            {!!st.live[b.threads[0]]?.busy ? "Working…" : retry() ? "Retry setup" : b.persistent ? "Send task" : "Run agent"}
          </button>
        </div>
      </article>
    );
  }

  return (
    <div class="page">
      <div class="page-head">
        <div>
          <PageTitle icon="sparkle">Agents</PageTitle>
          <Show when={selectedBot()}>
            <button class="linkish" onClick={() => selectBot(undefined)}>
              Show all agents
            </button>
          </Show>
          <p class="page-sub">Manage your agents and pin them to the sidebar.</p>
        </div>
        <select
          aria-label="Agent machine"
          disabled={busy() || (!!draft() && (!draft()?.persistent || !!draft()?.id))}
          value={host()}
          onChange={(e) => {
            selectBot(undefined);
            setHost(e.currentTarget.value);
            if(draft()) patch({projectId:"scratch",agent:agents()[0]?.name??"",model:""});
          }}
        >
          <option value="">{st.hello?.machine ?? "This machine"}</option>
          <For each={Object.keys(st.machines)}>{(m) => <option value={m}>{m}</option>}</For>
        </select>
        <Show when={!draft()}>
          <button class="btn primary" disabled={busy() || !agents().length} onClick={create}>
            New agent
          </button>
        </Show>
      </div>
      <Show when={!agents().length}>
        <p class="muted">Install a chat agent on this machine to create an agent.</p>
      </Show>
      <Show
        when={draft()}
        fallback={
          <Show when={!bots.error} fallback={<div class="error-text">{String(bots.error)}</div>}>
            <div class="groups bot-grid">
              <For
                each={bots()?.machine === host() ? bots()?.list.filter((b) => !selectedBot() || selectedBot()?.id === b.id) : []}
                fallback={<p class="muted">{bots.loading ? "Loading…" : "No agents on this machine yet."}</p>}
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
                let profile = d();
                const setup = profile.persistent && !profile.id;
                if (setup && profile.projectId==="scratch") {
                  const workspace = await callOn(host() || null,"projects.create",{name:"Agent "+profile.name.trim()});
                  profile = {...profile, projectId:workspace.id};
                  setDraft(profile);
                }
                const saved = await callOn(host() || null, "bots.save", profile);
                if (setup || pinned(host(), saved.id) || (saved.orchestrator && !d().id)) pinBot(host(), saved, true);
                setDraft(undefined);
                if (setup) {
                  selectBot({host:host(),id:saved.id,name:saved.name});
                  await refetch();
                  const thread = await callOn(host() || null,"bots.run",{id:saved.id,task:setupTask});
                  setSt("sessions",thread.id,thread);
                  openSession(thread.id);
                }
              });
            }}
          >
            <h2>{d().id ? "Edit agent" : "Add agent"}</h2>
            <Show when={!d().id}>
              <label>Agent type
                <select value={d().orchestrator ? "orchestrator" : d().persistent ? "persistent" : "task"} onChange={e=>changeMode(e.currentTarget.value)}>
                  <option value="persistent">Persistent · one ongoing thread</option>
                  <option value="task" disabled={!projects().length}>New thread per task</option>
                  <option value="orchestrator">Orchestrator for all sessions</option>
                </select>
              </label>
            </Show>
            <Show when={d().persistent}>
              <Show when={!d().id}>
                <label>Start from a role
                  <select onChange={e=>{
                    const role=e.currentTarget.value;
                    if(role) patch({name:role,instructions:role==="Reviewer"?"Review changes for regressions and missing tests. Report findings with file locations.":role==="Planner"?"Break requests into milestones and track decisions and blockers.":"Summarize new issues, identify duplicates and suggest priorities. Draft replies for review."});
                  }}>
                    <option value="">Custom</option><option>Reviewer</option><option>Planner</option><option>Triage</option>
                  </select>
                </label>
              </Show>
              <div class="skill-actions">Avatar <For each={[0,1,2,3,4,5]}>{i=>
                <button type="button" class="avatar-choice" aria-label={"Avatar "+(i+1)} aria-pressed={i===d().avatar} onClick={()=>patch({avatar:i})}><AgentAvatar index={i}/></button>
              }</For></div>
            </Show>
            <label>
              Name
              <input required value={d().name} placeholder="Release reviewer" onInput={(e) => patch({ name: e.currentTarget.value })} />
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
                  <Show when={d().persistent && !d().id}><option value="scratch">No project · own folder</option></Show>
                  <For each={projects()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
                </select>
              </label>
            </Show>
            <Show when={!d().persistent || !d().id} fallback={<p class="hint">Change the model in the agent’s thread.</p>}>
            <div>Agent and model
              <ModelPicker agents={agents()} agent={d().agent} model={d().model} effort={null} reasoning={false}
                pickModel={(agent,model) => patch({agent,model})} pickEffort={() => {}} />
            </div></Show>
            <label>
              {d().persistent ? "Job" : "Instructions"}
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
            <Show when={d().persistent || d().intervalHours}><label>
              Schedule
              <select value={d().intervalHours} onChange={(e) => patch({ intervalHours: Number(e.currentTarget.value) })}>
                <Show when={d().persistent}><option value="0.5">Every 30 minutes</option></Show><For each={botSchedules}>{(s) => <option value={s.hours}>{s.label}</option>}</For>
              </select>
            </label>
            </Show>
            <Show when={d().persistent && d().intervalHours}>
              <div class="skill-actions">
                <For each={["Sun","Mon","Tue","Wed","Thu","Fri","Sat"]}>{(day,i)=>{
                  const days=()=>d().weekdays ?? [0,1,2,3,4,5,6];
                  return <button type="button" class="btn" aria-pressed={days().includes(i())} onClick={()=>patch({weekdays:days().includes(i())?days().filter(x=>x!==i()):[...days(),i()]})}>{day}</button>;
                }}</For>
              </div>
              <div class="skill-actions">Machine hours
                <input aria-label="Start hour" type="number" min="0" max="23" value={d().startHour??0} onInput={e=>patch({startHour:e.currentTarget.valueAsNumber})}/> to
                <input aria-label="End hour" type="number" min="1" max="24" value={d().endHour??24} onInput={e=>patch({endHour:e.currentTarget.valueAsNumber})}/>
              </div>
            </Show>
            <p class="hint">
              Runs use Ask permissions. <Show when={d().persistent}>Scheduled runs use your agent plan even when this app is closed, while the machine is online.</Show>
            </p>
            <div class="section-head">
              <button type="button" class="btn" disabled={busy()} onClick={() => setDraft(undefined)}>
                Cancel
              </button>
              <button class="btn primary" disabled={busy()}>
                {d().persistent && !d().id ? "Add agent" : "Save agent"}
              </button>
            </div>
          </form>
        )}
      </Show>
    </div>
  );
}
