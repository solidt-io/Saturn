import { AgentAvatar } from "./AgentAvatar.tsx";
import {projectColor} from "../projectColors.ts";
import {pressureWarning,threadPressure} from "../t3/hostPressure.ts";
import {GroupHost,groupThreads,assignGroup,groupOf,ThreadRows} from "./ThreadGroups.tsx";
import {placePinnedGroups} from "../t3/threadGroups.ts";
import {useJumpHints} from "../threadJumps.ts";
import { SidebarDrafts } from "./SidebarDrafts.tsx";
import { SidebarGitHubActivity } from "./SidebarGitHubActivity.tsx";
import { toggleSidebarCollapsed } from "./NavigationRail.tsx";
import { Portal } from "solid-js/web";
import { threadHover, enterThread, leaveThread, pressThread, readContext } from "../threadIntent.ts";
import { indexReferences } from "../threadReferences.ts";
import { openLink } from "../browser.ts";
import { openSettings } from "./SettingsView.tsx";
import { flatThreads, toggleFlat, rowLayout } from "./ThreadRows.tsx";
import { resolveSidebarRowLines, type SidebarRowToken } from "../t3/threadRowLayout.ts";
import { RunningTerminals } from "./RunningTerminals.tsx";
import { offerUndo, threadUndo, undoLatest } from "../threadUndo.ts";
import { hasDraft } from "../composerRecovery.ts";
import { setHandoff } from "../snapshots.ts";
import { snoozes, schedule, requestSnooze, SnoozeHost } from "./Snooze.tsx";
import { resolveAdjacentThreadId, resolveSidebarSweepKeys } from "../t3/sidebarNavigation.ts";

import { copyThread, copyBranch, threadDrag } from "../threadLinks.ts";
import { sendToMachine } from "./SendToMachine.tsx";
import { detach, openChild, focusPane, visibleLayout } from "../editors.ts";
import { pins, pinBot, pinRevision, selectBot, type Pin } from "../botPins.ts";
import { members, ownerOf } from "../workspaceStore.ts";
import { createRoot, For, Show, createEffect, on, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import { orchestratorProject, type Project, type Session } from "@saturn/protocol";
import {
  currentProject,
  addProject,
  archiveSession,
  callOn,
  connOf,
  homeOf,
  machineName,
  machineOf,
  newShell,
  markThreads,
  onScreen,
  openSession,
  phase,
  removeProject,
  renameSession,
  restartSession,
  setSt,
  st,
  stopSession,
  updatesAvailable,
} from "../state.ts";
import type { View } from "../state.ts";
import { ago } from "../format.ts";
import { forgeBadge } from "./ForgeView.tsx";
import { boardBadge, TaskNavigation } from "./BoardView.tsx";
import { keyOf, pretty, title } from "../keys.ts";
import { machineIcon } from "../machines.ts";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { type MenuItem, showMenu } from "../ui/Menu.tsx";
import { Slot } from "./PluginHost.tsx";
import { ProjectSettled, SettledThreads } from "./SettledThreads.tsx";
import { pluginViews, viewKey } from "../plugins.ts";
import { planPinnedReorder } from "../t3/threadSort.ts";
import { nextShownOrder, threadTitleMatchesQuery, type ShownOrder } from "../t3/threadSearch.ts";

const PIN_KEY = "saturn.sidebar.pins";
function storedRecent() {
  try { return localStorage.getItem("saturn.sidebar.sort") !== "created"; }
  catch { return false; }
}
function storedPins() {
  try {
    const entries = JSON.parse(localStorage.getItem(PIN_KEY) ?? "[]");
    return new Map<string, string>(entries.filter(([id, key]: [string, string]) =>
      typeof id === "string" && typeof key === "string" && /^[a-z]+$/.test(key)));
  } catch { return new Map<string, string>(); }
}
const [sessionPins, setPins] = createSignal(storedPins());
const pinIds = () => [...sessionPins()].sort(([a, x], [b, y]) =>
  x < y ? -1 : x > y ? 1 : a.localeCompare(b)).map(([id]) => id);
function placePin(id: string, index: number | null, notify = true) {
  const old = sessionPins().get(id);
  if (notify && index === null && old) offerUndo("Unpinned", () => restorePins([[id,old]]));
  const keys = new Map(sessionPins());
  if (index === null) keys.delete(id);
  else {
    const orderedIds = pinIds().filter(key => key !== id);
    orderedIds.splice(index, 0, id);
    for (const change of planPinnedReorder({ orderedIds, keysById: keys, movedId: id }))
      keys.set(change.id, change.orderKey);
  }
  savePins(keys);
}
function restorePins(entries: [string,string][]) {
  const keys = new Map(sessionPins());
  for (const [id,key] of entries) if (!keys.has(id)) keys.set(id,key);
  savePins(keys);
}
function savePins(keys:Map<string,string>) {
  setPins(keys);
  try { localStorage.setItem(PIN_KEY, JSON.stringify([...keys])); } catch {}
}
import { groupProjects, type Group } from "../groups.ts";
import { NEEDS_YOU, type Phase, phaseDot, phaseLabel, urgent } from "../phase.ts";
import { prefs } from "../prefs.ts";
import { set } from "./ThreadPane.tsx";

export function MachineIcon(p: { name: string | undefined }) {
  const icon = () => machineIcon(p.name);
  return (
    <Show when={icon() !== "🖥️"} fallback={<Icon name="laptop" />}>
      {icon()}
    </Show>
  );
}

export function statusDot(s: Session): string {
  return phaseDot(phase(s));
}

export function statusLabel(s: Session): string {
  return phaseLabel(phase(s), s, st.live[s.id]);
}

export function kindLabel(s: Session): string {
  if (s.kind === "agent") return [s.agent, s.modelLabel ?? s.model].filter(Boolean).join(" ");
  return s.kind;
}

const references = createRoot(()=>createMemo(()=>indexReferences(st.board,st.forge)));
function linkedTo(s:Session) {
  if(machineOf(s.id))return {issues:[],pr:undefined};
  return references()(s,(st.projects.find(p=>p.id===s.projectId)?.repos.length??0)>1);
}

function threadAgents() {
  return pinIds().map(id=>st.sessions[id]).filter(s=>s && s.view==="chat" && !s.archived && /^Agent:\s*\S/i.test(s.title))
    .map(s=>({host:machineOf(s.id)??"",id:s.id,name:s.title.replace(/^Agent:\s*/i,"")}));
}
const agentGroup = (pin:Pin)=>({id:"agent/"+pin.host+"/"+pin.id,name:pin.name,icon:"✦"});
export function sessionMenu(s: Session): MenuItem[] {
  const {pr,issues}=linkedTo(s);
  return [
    ...(s.view === "chat" ? [{ label: "Copy thread", run: () => void copyThread(s.id) }] : []),
    { label: sessionPins().has(s.id) ? "Unpin session" : "Pin session", run: () => placePin(s.id, sessionPins().has(s.id) ? null : 0) },
    ...(s.kind === "agent" && !onScreen().has(s.id) ? [{
      label: phase(pressing(s)) === "done" ? "Mark as read" : "Mark as unread",
      run: () => markThreads(withTabs(s).map(x => x.id), phase(pressing(s)) === "done"),
    }] : []),
    ...(pr && /^https?:\/\//i.test(pr.url) ? [{label:"Open pull request #"+pr.number,run:()=>openLink(pr.url)}] : []),
    ...issues.filter(i=>i.url && /^https?:\/\//i.test(i.url)).map(i=>({label:"Open issue "+i.label,run:()=>openLink(i.url!)})),
    ...(s.branch ? [{label:"Copy branch name",run:()=>void copyBranch(s.branch!)}] : []),
    snoozes().has(s.id) ? {label:"Wake now",run:()=>schedule([s.id])} :
      {label:"Snooze…",disabled:needsResponse(s),run:()=>requestSnooze([s.id])},
    {label:"Group threads…",run:()=>groupThreads([s.id])},
    ...[...pins(),...threadAgents()].filter(pin=>pin.id!==s.id).map(pin=>({
      label:"Move to agent · "+pin.name,run:()=>assignGroup([s.id],agentGroup(pin))
    })),
    ...(groupOf(s.id)?[{label:"Remove from group",run:()=>assignGroup([s.id])}]:[]),
    { label: "Rename…", run: () => renameSession(s.id) },
    ...(s.view === "chat" ? [{ label: "Send to machine…", run: () => void sendToMachine(s) }] : []),
    s.status === "exited"
      ? { label: "Restart", run: () => void restartSession(s.id) }
      : { label: "Stop thread", run: () => void stopSession(s.id) },
    { label: "Archive", run: () => void archiveSession(s.id) },
    "sep",
    { label: "Settle…", hint: pretty(keyOf("settle")), run: () => setSt("settle", s.id) },
  ];
}

const withTabs = (s: Session): Session[] => [s, ...members(s.id).map((id) => st.sessions[id]).filter((x) => x !== undefined)];

/** The thread, or the tab in it that asks most for you, so a tab that waits shows on the thread's row. */
function needsResponse(s: Session) {
  return withTabs(s).some(x => ["approval","question","failed","limited"].includes(phase(x)));
}
function pressing(s: Session): Session {
  const all = withTabs(s);
  const top = urgent(all.map(phase));
  return all.find((x) => phase(x) === top) ?? s;
}

/** project names the session's project, for lists that are not grouped by project. */
const [selection, select] = createSignal(new Set<string>());
let anchor: string | undefined;
const visibleRows = (list: HTMLElement) =>
  [...list.querySelectorAll<HTMLButtonElement>("button[data-thread-id]")].filter(b => b.getClientRects().length);
function extendSelection(list: HTMLElement, id: string, range: boolean, add: boolean) {
  const ids = visibleRows(list).map(b => b.dataset.threadId!);
  const next = new Set(add ? selection() : []);
  if (range) {
    if (!anchor || !ids.includes(anchor)) anchor = ids.find(key => key === st.active) ?? id;
    for (const key of resolveSidebarSweepKeys(ids, anchor, id, () => true)) next.add(key);
  } else {
    anchor = id;
    if (next.has(id)) next.delete(id);
    else next.add(id);
  }
  select(next);
}
function selectionMenu():MenuItem[]{
  const ids=[...selection()].filter(id=>st.sessions[id]);
  const all=ids.flatMap(id=>withTabs(st.sessions[id]));
  const done=(fn:()=>void)=>()=>{fn();select(new Set<string>());};
  return [
    {label:"Group threads…",run:done(()=>groupThreads(ids))},
    ...(ids.some(groupOf)?[{label:"Remove from group",run:done(()=>assignGroup(ids))}]:[]),
    {label:"Mark as read",run:done(()=>markThreads(all.map(s=>s.id),true))},
    {label:"Mark as unread",disabled:!all.some(s=>s.kind==="agent" && !onScreen().has(s.id)),run:done(()=>markThreads(all.map(s=>s.id),false))},
    {label:"Snooze…",disabled:ids.some(id=>needsResponse(st.sessions[id])),run:done(()=>requestSnooze(ids))},
    ...(ids.some(id=>snoozes().has(id))?[{label:"Wake now",run:done(()=>schedule(ids))}]:[]),
    {label:"Pin selected",run:()=>bulkPin(true)},
    {label:"Unpin selected",run:()=>bulkPin(false)}
  ];
}
function bulkPin(pin: boolean) {
  const ids = [...selection()].filter(id => !!st.sessions[id]);
  const previous = [...sessionPins()].filter(([id])=>ids.includes(id));
  if (!pin && previous.length) offerUndo("Unpinned " + previous.length, () => restorePins(previous));
  for (const id of ids.reverse()) {
    if (sessionPins().has(id) !== pin) placePin(id, pin ? 0 : null, false);
  }
  select(new Set<string>());
}

const childSessions = createRoot(() => createMemo(() => {
  const byParent = new Map<string, Session[]>();
  for (const s of Object.values(st.sessions)) {
    if (!s.parentId || s.archived) continue;
    const children = byParent.get(s.parentId) ?? [];
    children.push(s);
    byParent.set(s.parentId, children);
  }
  return byParent;
}));

// A single popup for every row, including pinned and search results.
function ThreadHoverCard(){
  createEffect(()=>{
    if(!threadHover())return;
    const dismiss=()=>leaveThread();
    window.addEventListener("scroll",dismiss,true);
    window.addEventListener("keydown",dismiss);
    window.addEventListener("blur",dismiss);
    onCleanup(()=>{
      window.removeEventListener("scroll",dismiss,true);
      window.removeEventListener("keydown",dismiss);
      window.removeEventListener("blur",dismiss);
    });
  });
  return <Show when={threadHover()} keyed>{intent=>{
    const row=intent.target.getBoundingClientRect();
    const session=()=>st.sessions[intent.id];
    const [context]=createResource(()=>session()?.view==="chat" && connOf(intent.id)==="open" && !st.live[intent.id]?.busy?intent.id:false,readContext);
    const width=Math.min(320,window.innerWidth-16);
    const x=row.right+width+8<window.innerWidth?row.right+6:Math.max(8,row.left-width-6);
    return <Portal><Show when={session()}>{s=>
      <div id="thread-preview" role="tooltip" class="thread-preview" style={{left:x+"px",width:width+"px",top:row.top+"px"}}
        ref={el=>{
          const fit=()=>el.style.top=Math.max(8,Math.min(row.top,window.innerHeight-el.offsetHeight-8))+"px";
          const resize=new ResizeObserver(fit);
          resize.observe(el);
          onCleanup(()=>resize.disconnect());
        }}>
        <strong dir="auto">{s().title}</strong>
        <span>{s().repo} · {machineName(s().id)}</span>
        <Show when={s().branch}><span><Icon name="branch" size={13}/> {s().branch}</span></Show>
        <span>{kindLabel(s())} · {statusLabel(pressing(s()))}</span>
        <Show when={s().view==="chat"}>
          <span>{s().access} · {ago(s().lastActivity)}</span>
          <Show when={context()?.used!=null}>
            <span>{context()?.used?.toLocaleString()}{context()?.limit?" / "+context()?.limit?.toLocaleString():""} tokens</span>
          </Show>
        </Show>
        <Show when={linkedTo(s()).pr}>{pr=><span>PR #{pr().number} · {pr().title}</span>}</Show>
        <For each={linkedTo(s()).issues}>{i=><span>{i.label} · {i.title}</span>}</For>
      </div>}
    </Show></Portal>;
  }}</Show>;
}

function PressureIcon(p:{note:string}){
  return <Show when={p.note}><span class="host-warning" role="img" aria-label={p.note} title={p.note}><Icon name="warn" size={14}/></span></Show>;
}
function pressureFor(id:string){
  const host=machineOf(id);
  const usage=host?st.machines[host]?.usage:st.usage;
  return connOf(id)==="open"?threadPressure(usage?.machine.pressure,id):"";
}
function SessionRow(p: { s: Session; project?: string; snippet?: string }) {
  const pinned = () => sessionPins().has(p.s.id);
  const on = () => st.active === p.s.id && st.view === "terminal";
  const ph = () => phase(pressing(p.s));
  const label = () => statusLabel(pressing(p.s));
  const loud = () => ph() !== "idle" && ph() !== "ended";
  const project = () => p.project || st.projects.find(x=>x.id===p.s.projectId)?.name || p.s.repo;
  const initials = () => {
    const words=project().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
    return (words.length>1 ? words[0][0]+words[1][0] : project().slice(0,2)).toUpperCase();
  };
  const color = () => [...project()].reduce((sum,c)=>(sum*31+c.charCodeAt(0))%360,0);
  const terminals = () => withTabs(p.s).filter(s=>s.view==="terminal" && s.status!=="exited").length;
  const [expanded, expand] = createSignal(false);
  const kids = createMemo(() => [
    ...withTabs(p.s).slice(1).filter(s => s.view === "chat" && !s.parentId),
    ...(childSessions().get(p.s.id) ?? []),
  ]);
  const children = () => kids().length;
  const running = () => kids().filter(s => ["working", "background"].includes(phase(s))).length;
  const badge = () => <Show when={children()}>
    <span role="button" tabindex="0" aria-label="Subagents and side chats" aria-expanded={expanded()}
      class="child-count" title="Subagents and side chats"
      onClick={e=>{ e.stopPropagation(); expand(v=>!v); }}
      onKeyDown={e=>{if(e.key==="Enter" || e.key===" "){e.preventDefault(); e.stopPropagation(); expand(v=>!v);}}}>
      <Show when={running()} fallback={<Icon name="sparkle" size={12}/>}><i/></Show>{running() || children()}
    </span>
  </Show>;
  const linked=createMemo(()=>linkedTo(p.s));
  const lines=["top","middle","bottom"] as const;
  const content = ({id}:SidebarRowToken) => {
    switch(id) {
      case "environment": return !!machineOf(p.s.id);
      case "agents": return !!p.s.agent;
      case "branch": return !!p.s.branch;
      case "terminals": return !!terminals();
      case "subagents": return !!children();
      case "pullRequest":return !!linked().pr;
      case "issues":return !!linked().issues.length;
      default:return true;
    }
  };
  const visible = createMemo(()=>resolveSidebarRowLines({
    lines:rowLayout(),keepLines:rowLayout().keepLines,hasContent:content,
    titleLine:lines.find(line=>rowLayout()[line].some(t=>t.id==="title"))??"middle",
  }));
  function render(t:SidebarRowToken) {
    switch(t.id) {
      case "title":return <>
        <PressureIcon note={pressureFor(p.s.id)}/>
        <Show when={hasDraft(p.s.id)}><span class="draft-marker" title="Unsent draft or queued messages" aria-label="Draft">✎</span></Show>
        <span class="session-title" classList={{wrap:t.form==="wrap"}}>{p.s.title}</span>
        <Show when={members(p.s.id).length}><span class="thread-count">{members(p.s.id).length+1} tabs</span></Show></>;
      case "time":return <Show when={snoozes().get(p.s.id)} fallback={
        <Show when={loud()} fallback={<span class="session-age">{ago(p.s.lastActivity)}</span>}>
          <span class="phase" title={label()}><span class={`dot ${phaseDot(ph())}`} />{ph()==="background"?"Background":label()}</span>
        </Show>}>
        {at=><span class="session-age" title={new Date(at()).toLocaleString()}><Icon name="clock" size={12}/> {new Date(at()).toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"})}</span>}
      </Show>;
      case "projectIcon":return <span class="thread-monogram" style={{"--hue":String(color())}}>{initials()}</span>;
      case "projectName":return <span class="thread-field">{project()}</span>;
      case "environment":return <Show when={machineOf(p.s.id)}>{m=><span class="thread-field" title={m()}><span class="srow-ic"><MachineIcon name={m()}/></span>{t.form==="wide"?m():""}</span>}</Show>;
      case "branch":return <Show when={p.s.branch}>{branch=><span class="thread-field" title={branch()}><Icon name="branch" size={13}/>{t.form==="wide"?branch():""}</span>}</Show>;
      case "agents":return <Show when={p.s.agent}><span class="thread-agent" title={p.s.modelLabel||p.s.model||p.s.agent!}>{p.s.agent}</span></Show>;
      case "terminals":return <Show when={terminals()}><span title="Active terminal sessions"><Icon name="terminal" size={13}/>{terminals()>1?terminals():""}</span></Show>;
      case "subagents":return badge();
      case "pullRequest":return <Show when={linked().pr}>{pr=>
        <span class="thread-ref" title={[pr().title,pr().review,pr().ci].filter(Boolean).join(" · ")}>
          <span classList={{dot:true,"dot-ok":pr().ci==="success","dot-bad":pr().ci==="failure","dot-wait":pr().ci==="pending"}}/>PR #{pr().number}
        </span>}</Show>;
      case "issues":return <Show when={linked().issues.length}>
        <span class="thread-ref" title={linked().issues.map(i=>i.title).join("\n")}>{linked().issues.map(i=>i.label).join(", ")}</span></Show>;
      case "spacer":return <span class="grow"/>;
    }
  }
  return (
    <><div draggable={pinned() || p.s.view==="chat"} onDragStart={e => {
      if(pinned()) e.dataTransfer?.setData("application/x-saturn-pin", p.s.id);
      if(p.s.view==="chat") e.dataTransfer?.setData(threadDrag,JSON.stringify(selection().has(p.s.id) ? [...selection()] : [p.s.id]));
    }}
      onDragOver={e => { if ((pinned() && e.dataTransfer?.types.includes("application/x-saturn-pin")) ||
          (p.s.view === "chat" && e.dataTransfer?.types.includes("Files"))) e.preventDefault(); }}
      onDrop={e => {
        if (p.s.view === "chat" && e.dataTransfer?.files.length) {
          e.preventDefault();
          setHandoff({sid:p.s.id, files:Array.from(e.dataTransfer.files),text:""});
          openSession(p.s.id);
          return;
        }
        const id = e.dataTransfer?.getData("application/x-saturn-pin");
        if (!id || !pinned() || !sessionPins().has(id) || id === p.s.id) return;
        e.preventDefault();
        const rect = e.currentTarget.getBoundingClientRect();
        const index = pinIds().filter(key => key !== id).indexOf(p.s.id);
        placePin(id, index + Number(e.clientY > rect.top + rect.height / 2));
      }}
      classList={{ srow: true, unread: ph() === "done", selected: selection().has(p.s.id), on: on(), offline: connOf(p.s.id) !== "open", [`ph-${ph()}`]: true }}
      onContextMenu={(e) => {
        if (selection().has(p.s.id) && selection().size > 1) {
          showMenu(e, selectionMenu(), selection().size + " threads");
        } else showMenu(e, sessionMenu(p.s), p.s.title);
      }}
    >
      <button
        class="session"
        ref={el=>onCleanup(()=>leaveThread(el))}
        aria-describedby={threadHover()?.id===p.s.id?"thread-preview":undefined}
        onPointerEnter={e=>{if(e.pointerType==="mouse" && !e.buttons)enterThread(p.s.id,e.currentTarget);}}
        onPointerLeave={e=>leaveThread(e.currentTarget)}
        onPointerDown={e=>{if(e.button===0)pressThread(p.s.id);else leaveThread();}}
        onFocus={e=>{if(e.currentTarget.matches(":focus-visible"))enterThread(p.s.id,e.currentTarget);}}
        onBlur={e=>leaveThread(e.currentTarget)}
        data-thread-id={p.s.id}
        aria-pressed={selection().has(p.s.id)}
        onClick={e => {
          if (e.shiftKey || e.ctrlKey || e.metaKey) {
            extendSelection(e.currentTarget.closest<HTMLElement>(".projects")!, p.s.id, e.shiftKey, e.ctrlKey || e.metaKey);
            return;
          }
          select(new Set<string>());
          anchor = p.s.id;
          openSession(p.s.id);
        }}
        aria-current={on() ? "page" : undefined}
      >
        <span class="session-body thread-details">
          <For each={lines}>{line=><Show when={visible()[line]}>{tokens=>
            <span class="thread-line"><For each={tokens()}>{render}</For>
              <Show when={line===lines.find(l=>visible()[l]?.some(t=>t.id==="title")) && !lines.some(l=>visible()[l]?.some(t=>t.id==="subagents"))}>{badge()}</Show>
            </span>
          }</Show>}</For>
          <Show when={p.snippet}><span class="session-snippet">{p.snippet}</span></Show>
        </span>
      </button>
      <button
        class="srow-settle"
        onClick={() => setSt("settle", p.s.id)}
        title={title("Settle…", "settle")}
        aria-label={`Settle ${p.s.title}`}
      >
        <Icon name="settle" size={14} />
      </button>
    </div>
    <Show when={expanded() && children()}>
      <div class="child-threads">
        <For each={kids()}>{child=>
          <button title={child.title+" · "+statusLabel(child)} classList={{on:onScreen().has(child.id)}}
            onClick={()=>openChild(p.s.id,child.id)}
            onContextMenu={e=>showMenu(e,[
              {label:"Open beside",run:()=>openChild(p.s.id,child.id,"side")},
              {label:"Open in main view",run:()=>openChild(p.s.id,child.id,"main")},
              ...(!child.parentId ? [{label:"Move to Threads",run:()=>detach(p.s.id,child.id)}] : []),
            ],child.title)}>
            <span class={"dot "+statusDot(child)}/><span class="session-title">{child.title}</span>
            <small>{child.parentId ? child.agent : "Side chat"}</small>
          </button>
        }</For>
      </div>
    </Show></>
  );
}

const COLLAPSED_KEY = "saturn.collapsed";

function storedCollapsed(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "{}") as Record<string, boolean>;
  } catch {
    return {};
  }
}

function Footer() {
  return (
    <div class="sidebar-foot">
      <div class="foot-row">
        <Show when={prefs().nav_position === "bottom"}><RunningTerminals /></Show>
        <button class="machine" onClick={() => setSt("machinesOpen", true)} title="Machines">
          <span class="srow-ic machine-here">
            <MachineIcon name={st.hello?.machine} />
            <span classList={{ dot: true, conn: true, [`conn-${st.conn}`]: true }} aria-hidden="true" />
          </span>
          <span class="machine-name">{st.hello?.machine ?? "saturnd"}</span>
          <Show when={st.usage?.machine}>
            <PressureIcon note={st.conn==="open"?pressureWarning(st.usage?.machine.pressure):""}/>
            <span class="machine-cpu">{st.usage!.machine.cpu.toFixed(0)}%</span>
          </Show>
          <For each={Object.values(st.machines)}>
            {(m) => (
              <span class="srow-ic" title={`${m.name}: ${m.conn === "open" ? "connected" : "offline"}`}>
                <PressureIcon note={m.conn==="open"?pressureWarning(m.usage?.machine.pressure):""}/>
                <MachineIcon name={m.name} />
                <span classList={{ dot: true, conn: true, [`conn-${m.conn}`]: true }} aria-hidden="true" />
              </span>
            )}
          </For>
        </button>
        <Show when={prefs().nav_position === "bottom"}>
        <button
          classList={{ "icon-btn": true, "update-btn": true, on: st.updatesOpen }}
          onClick={() => setSt("updatesOpen", true)}
          title={updatesAvailable() ? `Updates (${updatesAvailable()} available)` : "Updates"}
          aria-label="Updates"
        >
          <Icon name="update" />
          <Show when={updatesAvailable() || st.uiStale}>
            <span class="update-badge" aria-hidden="true" />
          </Show>
        </button>
        <button
          classList={{ "icon-btn": true, on: st.view === "usage" }}
          onClick={() => setSt("view", "usage")}
          title={title("Usage", "view.usage")}
          aria-label="Usage"
        >
          <Icon name="usage" />
        </button>
        <button
          classList={{ "icon-btn": true, on: st.view === "settings" }}
          onClick={() => setSt("view", st.view === "settings" ? "terminal" : "settings")}
          title={title("Settings", "view.settings")}
          aria-label="Settings"
        >
          <Icon name="gear" />
        </button>
        </Show>
      </div>
    </div>
  );
}

const SECTIONS: { key: string; label: string; phases: Phase[] }[] = [
  { key: "status:you", label: "Needs you", phases: NEEDS_YOU },
  { key: "status:working", label: "Working", phases: ["working", "background"] },
  { key: "status:limited", label: "Limited", phases: ["limited"] },
  { key: "status:idle", label: "Idle", phases: ["idle", "failed", "ended"] },
];

/** Every session in one list per phase, what waits on you first; within a section the most pressing, then the newest. */
function ByStatus(p: { pinned:Set<string>; includes: (id:string)=>boolean; standalone: boolean; collapsed: Record<string, boolean>; fold(key: string): void }) {
  const [showStopped, setShowStopped] = createSignal(false);
  const name = (s: Session) => st.projects.find((x) => x.id === s.projectId)?.name;
  const all = createMemo(() =>
    Object.values(st.sessions)
      .filter((s) => p.includes(s.id) && !s.archived && (!s.parentId || !st.sessions[s.parentId] || st.sessions[s.parentId]?.archived) && !ownerOf(s.id) && name(s) !== undefined)
      .filter((s) => s.kind === "agent" || members(s.id).length || p.standalone)
      .filter(s => !p.pinned.has(s.id) && !snoozes().has(s.id)).sort((a, b) => b.lastActivity - a.lastActivity),
  );
  const live = (s: Session) => st.tabs.includes(s.id) || withTabs(s).some((x) => x.status !== "exited");
  const shown = () => all().filter(live);
  const stopped = () => all().filter((s) => !live(s));
  const rank = (s: Session) => NEEDS_YOU.indexOf(phase(pressing(s)));
  const of = (phases: Phase[]) =>
    shown()
      .filter((s) => phases.includes(phase(pressing(s))))
      .sort((a, b) => rank(a) - rank(b));
  return (
    <>
      <For each={SECTIONS}>
        {(sec) => (
          <Show when={of(sec.phases).length}>
            <div class="project">
              <div class="project-head">
                <button
                  class="chev"
                  onClick={() => p.fold(sec.key)}
                  aria-expanded={!p.collapsed[sec.key]}
                  aria-label={`${p.collapsed[sec.key] ? "Expand" : "Collapse"} ${sec.label}`}
                >
                  <Icon name={p.collapsed[sec.key] ? "chev-r" : "chev-d"} size={12} />
                </button>
                <span class="project-name">{sec.label}</span>
                <span class="count">{of(sec.phases).length}</span>
              </div>
              <Show when={!p.collapsed[sec.key]}>
                <ThreadRows rows={of(sec.phases)} section={sec.key}>{s=><SessionRow s={s} project={name(s)}/>}</ThreadRows>
              </Show>
            </div>
          </Show>
        )}
      </For>
      <Show when={!shown().length && st.projects.length}>
        <div class="empty-sessions">{stopped().length ? "Nothing running" : "No sessions yet"}</div>
      </Show>
      <Show when={stopped().length}>
        <button class="stopped-toggle" onClick={() => setShowStopped((v) => !v)} aria-expanded={showStopped()}>
          {showStopped() ? "Hide" : "Show"} {stopped().length} stopped
        </button>
        <Show when={showStopped()}>
          <For each={stopped()}>{(s) => <SessionRow s={s} project={name(s)} />}</For>
        </Show>
      </Show>
    </>
  );
}


function PinnedBots(p:{publish:(ids:string[])=>void}) {
  const [tick, setTick] = createSignal(0);
  const timer = setInterval(() => setTick((n) => n + 1), 30000);
  onCleanup(() => clearInterval(timer));
  const hosts = createMemo(() => [...new Set(pins().map((p) => p.host))]);
  const [lists] = createResource(
    () => {
      tick();
      pinRevision();
      return hosts().filter((h) => (h ? st.machines[h]?.conn : st.conn) === "open");
    },
    async (names) =>
      new Map(await Promise.all(names.map(async (name) => [name, await callOn(name || null, "bots.list", {}).catch(() => [])] as const))),
  );
  createEffect(()=>p.publish([
    ...threadAgents().map(pin=>pin.id),
    ...pins().flatMap(pin=>lists()?.get(pin.host)?.find(b=>b.persistent && b.id===pin.id)?.threads.slice(0,1) ?? []),
  ]));
  function manage(pin: Pin & {edit?:boolean}) {
    selectBot(pin);
    setSt("view", "bots");
  }
  const [collapsed,fold] = createSignal(localStorage.getItem("saturn.agents.fold")==="1");
  const tiles = createMemo(()=>[...pins(),...threadAgents()]);
  const [peek,setPeek]=createSignal<{pin:Pin; left:number; top:number}>();
  let timeout: ReturnType<typeof setTimeout>;
  const dismiss = ()=>{clearTimeout(timeout);timeout=setTimeout(()=>setPeek(undefined),180);};
  onCleanup(()=>clearTimeout(timeout));
  return <>
    <div class="side-head agent-shelf-head">
      <button class="grow" aria-expanded={!collapsed()} onClick={()=>{
        localStorage.setItem("saturn.agents.fold",collapsed()?"0":"1"); fold(!collapsed());
      }}>Agents <small>{tiles().length}</small> {collapsed()?"›":"⌄"}</button>
      <button class="icon-btn small" aria-label="Manage agents" title="Manage agents" onClick={()=>{selectBot(undefined);setSt("view","bots");}}><Icon name="more"/></button>
      <button class="icon-btn small" aria-label="Add agent" title="Add agent" onClick={()=>manage({host:machineOf(currentProject()?.id)??"",id:"",name:""})}><Icon name="plus"/></button>
    </div>
    <div class="agent-grid" aria-label="Persistent agents">
      <For each={tiles()}>{pin=>{
        const bot=()=>lists()?.get(pin.host)?.find(b=>b.id===pin.id);
        const manual = ()=>!!st.sessions[pin.id] && sessionPins().has(pin.id);
        const latest=()=>manual()?st.sessions[pin.id]:bot()?.threads.map(id=>st.sessions[id]).find(s=>s && !s.archived);
        const active=()=>!!latest() && latest()?.id===st.active && st.view==="terminal";
        const name=()=>bot()?.name ?? pin.name;
        const work=createMemo(()=>Object.values(st.sessions).filter(s=>groupOf(s.id)?.id===agentGroup(pin).id));
        const menu=():MenuItem[]=>[
          ...(manual() ? [{label:"Rename…",run:()=>renameSession(pin.id)}] :
            [{label:"Edit agent…",run:()=>manage({...pin,edit:true})}]),
          ...work().map(s=>({label:s.title,hint:s.archived?"Settled":statusLabel(s),run:()=>openSession(s.id)})),
          {label:"Unpin from sidebar",run:()=>manual()?placePin(pin.id,null):pinBot(pin.host,pin,false)}
        ];
        return <Show when={!collapsed() || active() || (latest() && (needsResponse(latest()!) || phase(latest()!)==="done"))}>
          <div class="agent-tile" classList={{on:active()}}
            onMouseEnter={e=>{
              clearTimeout(timeout);
              setPeek(undefined);
              if(!work().length) return;
              const bounds=e.currentTarget.getBoundingClientRect();
              timeout=setTimeout(()=>setPeek({pin,left:Math.min(bounds.right,window.innerWidth-275),top:Math.max(4,Math.min(bounds.top,window.innerHeight-275))}),300);
            }}
            onMouseLeave={dismiss}
            onContextMenu={e=>{dismiss();showMenu(e,menu(),name());}}>
            <Show when={peek()?.pin===pin && work().length}>
              <Portal><div class="agent-work" style={{left:peek()!.left+"px",top:peek()!.top+"px"}}
                onMouseEnter={()=>clearTimeout(timeout)} onMouseLeave={dismiss}>
                <strong>{name()} · Work threads</strong>
                <For each={work()}>{s=><button onClick={()=>{setPeek(undefined);openSession(s.id);}}>
                  <span class={"dot "+statusDot(s)}/><span class="session-title">{s.title}</span><small>{s.archived?"Settled":statusLabel(s)}</small>
                </button>}</For>
              </div></Portal>
            </Show>
            <button disabled={!manual() && !lists()?.has(pin.host)} title={[name(),pin.host||st.hello?.machine,latest() && statusLabel(latest()!),].filter(Boolean).join("\n")}
              onClick={()=>latest()?openSession(latest()!.id):manage(pin)}>
              <span class="agent-face"><AgentAvatar index={bot()?.avatar ?? pin.id.charCodeAt(0)}/>
                <Show when={latest()}>{s=><span class={"dot "+statusDot(pressing(s()))}/>}</Show>
              </span>
              <span class="session-title">{name()}</span>
            </button>
            <button class="icon-btn small" aria-label={"Manage "+name()} onClick={e=>showMenu(e.currentTarget,menu(),name())}><Icon name="more"/></button>
          </div>
        </Show>;
      }}</For>
    </div>
  </>;
}

const terminalPreference = "saturn.sidebar.standalone";
export function Sidebar() {
  useJumpHints(i=>keyOf("thread.jump."+(i+1)));
  const [standalone, setStandalone] = createSignal(localStorage.getItem(terminalPreference) === "true");
  const [collapsed, setCollapsed] = createSignal<Record<string, boolean>>(storedCollapsed());
  const byStatus = () => prefs().sidebar_order === "status";
  const [host,setHost] = createSignal<string | null | undefined>();
  const includes = (id:string) => host() === undefined || host() === machineOf(id);
  const localName = () => st.hello?.machine ?? "This machine";
  const setFold = (value:boolean) => {
    const keys = byStatus() ? SECTIONS.map(s=>s.key) : groups().map(g=>g.key);
    const next = {...collapsed(), ...Object.fromEntries(keys.map(key=>[key,value]))};
    setCollapsed(next);
    try { localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next)); } catch {}
  };
  const [hideEmpty, setHideEmpty] = createSignal(localStorage.getItem("saturn.hideEmpty") === "true");
  const options = (el: HTMLElement | MouseEvent) =>
    showMenu(
      el,
      [
        {
          label: "Add project…", run: () => void addProject(),
        },
        { label: flatThreads()?"Group by project":"All threads together", run: () => {if(byStatus()) set({sidebar_order:"project"});toggleFlat();} },
        { label: "Customize thread rows…", run: () => openSettings("thread") },
        { label: "Collapse all", run: () => setFold(true) },
        { label: "Expand all", run: () => setFold(false) },
        { label: "Search threads and archives", run: () => setSt("view", "sessions") },
        {
          label: hideEmpty() ? "Show empty projects" : "Hide empty projects",
          run: () => localStorage.setItem("saturn.hideEmpty", String(setHideEmpty(v => !v))),
        },
        {
          label: standalone() ? "Hide standalone terminals" : "Show standalone terminals",
          run: () => {
            const value = setStandalone((v) => !v);
            localStorage.setItem(terminalPreference, String(value));
            if (st.view === "terminal") focusPane(visibleLayout().active);
          },
        },
      ],
      "Project display",
    );
  const fold = (id: string) => {
    const next = { ...collapsed(), [id]: !collapsed()[id] };
    setCollapsed(next);
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next));
    } catch {}
  };
  const groups = createMemo<Group[]>((before) => groupProjects(host() === undefined ? st.projects : st.projects.filter(p=>includes(p.id)), machineOf, before), []);
  const [search, setSearch] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [snippets, setSnippets] = createSignal(new Map<string, string>());
  createEffect(() => {
    const term = query().trim();
    setSnippets(new Map());
    if (!term) return;
    const machines = [null, ...Object.values(st.machines).filter(m => m.conn === "open").map(m => m.name)].filter(name=>host()===undefined || host()===name);
    let stale = false;
    const timer = setTimeout(() => {
      for (const machine of machines) {
        void callOn(machine, "sessions.search", { query: term, limit: 80 }).then(hits => {
          if (stale) return;
          const next = new Map(snippets());
          for (const hit of hits) {
            if (hit.session.archived || !hit.snippet || !st.sessions[hit.session.id]) continue;
            next.set(hit.session.id, hit.snippet);
          }
          setSnippets(next);
        }).catch(() => {});
      }
    }, 180);
    onCleanup(() => { stale = true; clearTimeout(timer); });
  });
  const [width, setWidth] = createSignal(Number(localStorage.getItem("saturn.sidebar.width")) || 278);
  const resize = (pixels: number) => {
    const value = Math.max(212, Math.min(540, Math.round(pixels)));
    setWidth(value);
    try { localStorage.setItem("saturn.sidebar.width", String(value)); } catch {}
  };
  const [recent, setRecent] = createSignal(storedRecent());
  const sort = (a: Session, b: Session) => (recent() ? b.lastActivity - a.lastActivity : b.createdAt - a.createdAt) || a.id.localeCompare(b.id);
  const asleep=createMemo(()=>[...snoozes()].sort((a,b)=>a[1]-b[1]).map(([id])=>st.sessions[id]).filter(s=>s && includes(s.id) && !s.archived && !ownerOf(s.id)));
  createEffect(()=>{
    const ids = [...snoozes()].filter(([id,at])=>at <= Date.now() || (st.sessions[id] && (st.sessions[id].archived || needsResponse(st.sessions[id])))).map(([id])=>id);
    if(ids.length) { schedule(ids); return; }
    if(!snoozes().size) return;
    const wake=()=>{const due=[...snoozes()].filter(([,at])=>at<=Date.now()).map(([id])=>id); if(due.length) schedule(due);};
    const timer=setInterval(wake,1000);
    window.addEventListener("focus",wake);
    onCleanup(()=>{clearInterval(timer);window.removeEventListener("focus",wake);});
  });
  const explicitPins = createMemo(() => pinIds().filter(id=>!snoozes().has(id) && !threadAgents().some(pin=>pin.id===id)).map(id => st.sessions[id]).filter(s => s && includes(s.id) && !s.archived && !ownerOf(s.id)));
  const pinned=createMemo(()=>{
    const pins=explicitPins().map(s=>({s,group:groupOf(s.id)}));
    if(!pins.some(x=>x.group))return explicitPins();
    const active=Object.values(st.sessions).filter(s=>groupOf(s.id) && !sessionPins().has(s.id) &&
      !snoozes().has(s.id) && includes(s.id) && !s.archived && !ownerOf(s.id) &&
      (!s.parentId || !st.sessions[s.parentId] || st.sessions[s.parentId]?.archived) && (s.kind==="agent" || members(s.id).length || standalone()))
      .sort(sort).map(s=>({s,group:groupOf(s.id)}));
    placePinnedGroups(pins,active);
    return pins.map(x=>x.s);
  });
  const [agentIds,setAgentIds] = createSignal<string[]>([]);
  const pinnedIds=createMemo(()=>new Set([...pinned().map(s=>s.id),...agentIds()]));
  const [activity, setActivity] = createSignal<(typeof SECTIONS)[number]>();
  // Count and filter the same root threads. A child tab's approval belongs to its parent row.
  const matches = createMemo(() => {
    const q = query().trim();
    const projects = new Map(st.projects.map(p => [p.id, p.name]));
    return Object.values(st.sessions).filter(s => includes(s.id) && !s.archived && !ownerOf(s.id) &&
      (!s.parentId || !st.sessions[s.parentId] || st.sessions[s.parentId]?.archived) && (!q || snippets().has(s.id) ||
        threadTitleMatchesQuery([s.title, s.branch, kindLabel(s), groupOf(s.id)?.name, projects.get(s.projectId), machineName(s.id)].join(" "), q)));
  });
  const activityRows = createMemo(() => matches().filter(s => !snoozes().has(s.id) &&
    (s.kind==="agent" || members(s.id).length || standalone() || pinnedIds().has(s.id)))
    .map(s=>({session:s, phase:phase(pressing(s))})));
  const results = createMemo<ShownOrder | null>(previous => {
    const q = query().trim();
    const filter = activity();
    if (!q && !filter) return null;
    const hits = filter ? activityRows().filter(row=>filter.phases.includes(row.phase)).map(row=>row.session) : [...matches()];
    return nextShownOrder(previous, JSON.stringify([q,filter?.key]), hits.sort(sort).map(s => s.id), hits.length);
  }, null);
  const closeSearch = () => { setSearch(false); setQuery(""); };
  let projects!: HTMLDivElement;
  createEffect(on(() => [query(), activity(), byStatus(), host(), st.view], () => { select(new Set<string>()); anchor = undefined; }));
  const nextThread = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || st.composer || st.palette || !projects?.isConnected ||
        document.querySelector('[data-popover=open], [role=dialog], dialog[open]')) return;
    if (event.key === "Escape" && selection().size) { select(new Set<string>()); return; }
    if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
        !["ArrowDown","ArrowUp"].includes(event.key) || event.target instanceof Element && event.target.closest(".term,.cm-editor")) return;
    const id = resolveAdjacentThreadId({
      currentThreadId: st.active, threadIds: visibleRows(projects).map(b => b.dataset.threadId!),
      direction: event.key === "ArrowDown" ? "next" : "previous",
    });
    if (id) { event.preventDefault(); openSession(id); }
  };
  window.addEventListener("keydown", nextThread);
  onCleanup(() => window.removeEventListener("keydown", nextThread));
  createEffect(on(() => st.active, id => {
    if (!id) return;
    const group = groups().find(g => g.projects.some(p => p.id === st.sessions[id]?.projectId));
    if (group && collapsed()[group.key] && !sessionPins().has(id)) fold(group.key);
    requestAnimationFrame(() => projects?.querySelector(".srow.on")?.scrollIntoView({ block: "nearest" }));
  }, { defer: true }));
  const byProject = createMemo(() => {
    const m = new Map<string, Session[]>();
    for (const s of Object.values(st.sessions)) {
      if (s.projectId===orchestratorProject) continue;
      if ((s.parentId && st.sessions[s.parentId] && !st.sessions[s.parentId]?.archived) || ownerOf(s.id)) continue;
      const list = m.get(s.projectId) ?? [];
      list.push(s);
      m.set(s.projectId, list);
    }
    return m;
  });
  const pinnedActivePhases = createMemo(() => {
    if (byStatus() || flatThreads() || !prefs().sidebar_pin_active) return { you: [] as Session[], working: [] as Session[], ids: new Set<string>() };
    const all = [...byProject().values()]
      .flat()
      .filter(
        (s) =>
          includes(s.id) &&
          !s.archived &&
          !pinnedIds().has(s.id) &&
          !snoozes().has(s.id) &&
          (s.kind === "agent" || members(s.id).length || standalone()),
      )
      .sort(sort);
    const you = all.filter((s) => NEEDS_YOU.includes(phase(pressing(s))));
    // An open shell alone is not agent activity. Keep it with its project.
    const working = all.filter((s) => {
      const session = pressing(s);
      return session.kind === "agent" && ["working", "background"].includes(phase(session));
    });
    return { you, working, ids: new Set([...you, ...working].map((s) => s.id)) };
  });
  const projectNameOf = (s: Session) => st.projects.find((x) => x.id === s.projectId)?.name;
  const compose = (projectId?: string, useProjectPlacement = true) =>
    setSt({
      composer: true,
      palette: false,
      seed: projectId ? { projectId, useProjectPlacement, branch: null, agent: null, model: null, prompt: "", attachments: [] } : null,
    });

  return (
    <nav class="sidebar" style={{ width: width() + "px" }} aria-label="Projects and threads">
      <div class="sidebar-grip" role="separator" aria-label="Sidebar width" aria-orientation="vertical"
        aria-valuemin={212} aria-valuemax={540} aria-valuenow={width()} tabindex={0}
        onDblClick={() => resize(278)}
        onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={e => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          const rect = e.currentTarget.parentElement!.getBoundingClientRect();
          resize(rect.left < 1 ? e.clientX - rect.left : rect.right - e.clientX);
        }}
        onKeyDown={e => {
          if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
          e.preventDefault();
          const side = e.currentTarget.closest('[data-sidebar="right"]') ? -1 : 1;
          resize(width() + side * (e.key === "ArrowLeft" ? -12 : 12));
        }} />
      <SnoozeHost/><GroupHost/>
      <ThreadHoverCard/>
      <div class="side-top">
        <div class="brand">
          <Icon name="logo" size={24} class="brand-logo" />
          Saturn
        </div>
        <div style={{ display: "flex", "align-items": "center", gap: "4px" }}>
          <button class="new-thread" onClick={() => compose()} title={title("New thread", "composer")} aria-label="New thread">
            <Icon name="compose" size={14} /> New
          </button>
          <button class="icon-btn small" onClick={toggleSidebarCollapsed} title="Collapse sidebar" aria-label="Collapse sidebar">
            <Icon name="sidebar" size={14} />
          </button>
        </div>
      </div>
      <Show when={st.view !== "board"} fallback={<TaskNavigation />}>
      <button class="side-search" onClick={() => setSt("palette", true)} title={title("Search", "palette")}>
        <Icon name="search" size={14} />
        <span>Search</span>
        <kbd>{pretty(keyOf("palette"))}</kbd>
      </button>

      <Slot name="sidebar.top" />
      <div class="activity-summary">
        <For each={SECTIONS.slice(0, 3)}>{section => {
          const count = createMemo(() => activityRows().filter(row => section.phases.includes(row.phase)).length);
          const active = () => activity() === section;
          return <Show when={section.key !== "status:limited" || count() || active()}>
            <button aria-pressed={active()} title={active() ? "Show all threads" : "Filter threads by " + section.label}
              onClick={() => {setActivity(active() ? undefined : section); projects.scrollTop = 0;}}>
              <span class={`dot ${phaseDot(section.phases[0])}`} /> {section.label} <strong>{count()}</strong>
            </button>
          </Show>;
        }}</For>
      </div>
      <PinnedBots publish={setAgentIds} />
      <div class="side-head" onContextMenu={options}>
        <h2>{byStatus() || flatThreads() ? "Threads" : "Projects"}</h2>

        <Show when={Object.keys(st.machines).length}>
          <button class="icon-btn small" aria-label="Filter environments" title="Filter environments" aria-pressed={host()!==undefined}
            onClick={e=>showMenu(e.currentTarget,[undefined,null,...Object.keys(st.machines)].map(name=>({
              label:(name===host()?"✓ ":"")+(name===undefined?"All environments":name??localName()),run:()=>setHost(name)
            })),"Filter environments")}><Icon name="globe" size={14}/></button>
        </Show>
        <button class="icon-btn small" aria-label="Search sessions" aria-pressed={search()} title="Search sessions"
          onClick={() => search() ? closeSearch() : setSearch(true)}><Icon name="search" size={14} /></button>
        <button class="icon-btn small" aria-label="Sort sessions" title="Sort sessions" onClick={e =>
          showMenu(e.currentTarget, [false, true].map(byActivity => ({
            label: (recent() === byActivity ? "✓ " : "") + (byActivity ? "Last activity" : "Newest first"),
            run: () => {
              setRecent(byActivity);
              try { localStorage.setItem("saturn.sidebar.sort", byActivity ? "recent" : "created"); } catch {}
            },
          })), "Sort sessions")}><Icon name="sort" size={14} /></button>
        <button
          classList={{ "icon-btn": true, small: true, on: byStatus() }}
          onClick={() => set({ sidebar_order: byStatus() ? "project" : "status" })}
          title={byStatus() ? "Group by project" : "Sort by status: what needs you first"}
          aria-label="Sort sessions by status"
          aria-pressed={byStatus()}
        >
          <Icon name="updown" size={14} />
        </button>
        <button class="icon-btn small" aria-label="Project display" title="Project display" onClick={(e) => options(e.currentTarget)}>
          <Icon name="more" />
        </button>
      </div>

      <Show when={host()!==undefined}>
        <button class="ns-item" aria-label="Clear environment filter" onClick={()=>setHost(undefined)}>
          <Icon name="globe" size={13}/> {host()??localName()} <span class="grow"/><Icon name="x" size={12}/>
        </button>
      </Show>
      <Show when={search()}>
        <input class="thread-search" aria-label="Filter sessions" placeholder="Search sessions, branches…"
          ref={el => queueMicrotask(() => el.focus())} value={query()} onInput={e => setQuery(e.currentTarget.value)}
          onKeyDown={e => {
            if (e.isComposing) return;
            if (e.key === "Escape") { e.stopPropagation(); closeSearch(); }
            if (e.key === "Enter" && results()?.keys.length) { openSession(results()!.keys[0]); closeSearch(); }
            if (e.key === "ArrowDown") { e.preventDefault(); projects.querySelector<HTMLButtonElement>(".session")?.focus(); }
          }} />
      </Show>
      <Show when={selection().size}>
        <div class="bulk-threads" data-escape="self">
          <span>{selection().size} selected</span><span class="grow" />
          <button onClick={() => { markThreads([...selection()].flatMap(id => st.sessions[id] ? withTabs(st.sessions[id]).map(x => x.id) : []), true); select(new Set<string>()); }}>Read</button>
          <button aria-label="Snooze selected" disabled={[...selection()].some(id=>!st.sessions[id] || needsResponse(st.sessions[id]))} onClick={()=>{requestSnooze([...selection()]);select(new Set<string>());}}><Icon name="clock" size={13}/></button>
          <button onClick={() => bulkPin(true)}>Pin</button>
          <button onClick={() => bulkPin(false)}>Unpin</button>
          <button class="icon-btn" aria-label="Selection actions" onClick={e=>showMenu(e.currentTarget,selectionMenu(),selection().size+" threads")}><Icon name="more" size={14}/></button>
          <button class="icon-btn" aria-label="Clear selection" onClick={() => select(new Set<string>())}><Icon name="x" /></button>
        </div>
      </Show>
      <div class="projects" ref={projects} onContextMenu={e => { if (!e.defaultPrevented) options(e); }} onKeyDown={e => {
        if (e.key === "Escape" && search()) { e.stopPropagation(); closeSearch(); return; }
        if (!["ArrowDown", "ArrowUp"].includes(e.key) || !e.target.matches(".session")) return;
        e.preventDefault();
        const buttons = visibleRows(projects);
        const i = buttons.indexOf(e.target as HTMLButtonElement);
        const delta = e.key === "ArrowDown" ? 1 : -1;
        const next = buttons[i + delta];
        if (!next || i < 0) return;
        if (e.shiftKey) {
          if (!selection().size) anchor = buttons[i].dataset.threadId;
          extendSelection(projects, next.dataset.threadId!, true, false);
        }
        next.focus();
      }}>
        <Show when={activity()}>{filter=>
          <div class="activity-filter">{filter().label}<button class="linkish" onClick={()=>setActivity(undefined)}>Clear filter</button></div>
        }</Show>
        <Show when={results()}>{result =>
          <For each={result().keys} fallback={<div class="empty-sessions">No matching sessions</div>}>
            {id => <Show when={st.sessions[id]}>{s => <SessionRow s={s()} snippet={snippets().get(id)} />}</Show>}
          </For>}
        </Show>
        <Show when={!results()}>
        <SidebarDrafts includes={includes}/>
        <Show when={asleep().length}>
          <div class="snoozed-threads">
            <button class="ns-item" aria-expanded={!!collapsed()["snoozed"]} onClick={()=>fold("snoozed")}>
              <Icon name="clock" size={13}/> Snoozed ({asleep().length}) <span class="grow"/><Icon name={collapsed()["snoozed"]?"chev-d":"chev-r"}/>
            </button>
            <Show when={collapsed()["snoozed"]}><ThreadRows rows={asleep()} section="snoozed">{s=><SessionRow s={s}/>}</ThreadRows></Show>
          </div>
        </Show>
        <Show when={pinned().length}>
          <div class="pinned-threads">
            <h2>Pinned</h2>
            <ThreadRows rows={pinned()} section="pinned">{s => <SessionRow s={s} />}</ThreadRows>
          </div>
        </Show>
        <Show when={byStatus()}>
          <ByStatus pinned={pinnedIds()} includes={includes} standalone={standalone()} collapsed={collapsed()} fold={fold} />
        </Show>
        <Show when={!byStatus() && flatThreads()}>
          <ThreadRows section="flat" rows={[...byProject().values()].flat().filter(s=>includes(s.id) && !s.archived &&
            !pinnedIds().has(s.id) && !snoozes().has(s.id) && (s.kind==="agent" || members(s.id).length ||
            (standalone() && (s.status!=="exited" || st.tabs.includes(s.id))))).sort(sort)}>
            {s=><SessionRow s={s}/>}
          </ThreadRows>
        </Show>
        <Show when={!byStatus() && !flatThreads() && pinnedActivePhases().you.length}>
          <div class="project">
            <div class="project-head">
              <button class="chev" onClick={() => fold("pin:you")} aria-expanded={!collapsed()["pin:you"]}>
                <Icon name={collapsed()["pin:you"] ? "chev-r" : "chev-d"} size={12} />
              </button>
              <span class="project-name">Needs you</span>
              <span class="count">{pinnedActivePhases().you.length}</span>
            </div>
            <Show when={!collapsed()["pin:you"]}>
              <ThreadRows rows={pinnedActivePhases().you} section="pin:you">
                {(s) => <SessionRow s={s} project={projectNameOf(s)} />}
              </ThreadRows>
            </Show>
          </div>
        </Show>
        <Show when={!byStatus() && !flatThreads() && pinnedActivePhases().working.length}>
          <div class="project">
            <div class="project-head">
              <button class="chev" onClick={() => fold("pin:working")} aria-expanded={!collapsed()["pin:working"]}>
                <Icon name={collapsed()["pin:working"] ? "chev-r" : "chev-d"} size={12} />
              </button>
              <span class="project-name">Working</span>
              <span class="count">{pinnedActivePhases().working.length}</span>
            </div>
            <Show when={!collapsed()["pin:working"]}>
              <ThreadRows rows={pinnedActivePhases().working} section="pin:working">
                {(s) => <SessionRow s={s} project={projectNameOf(s)} />}
              </ThreadRows>
            </Show>
          </div>
        </Show>
        <For each={byStatus() || flatThreads() ? [] : groups()}>
          {(g) => {
            const p = () => g.projects[0];
            const ids = () => g.projects.map((x) => x.id);
            const rows = createMemo(() =>
              ids()
                .flatMap((id) => byProject().get(id) ?? [])
                .filter(s => !pinnedIds().has(s.id) && !snoozes().has(s.id) && !pinnedActivePhases().ids.has(s.id)).sort(sort),
            );
            const threads = () =>
              rows().filter(
                (s) => s.kind === "agent" || members(s.id).length || (standalone() && (s.status !== "exited" || st.tabs.includes(s.id))),
              );
            const on = (id: string) => machineOf(id) ?? st.hello?.machine ?? "this machine";
            const machines = () => [...new Set(g.projects.map((x) => on(x.id)))];
            const where = (x: Project) => {
              const twins = g.projects.filter((y) => on(y.id) === on(x.id));
              if (twins.length === 1) return on(x.id);
              const home = homeOf(x.id);
              const dir = x.repos[0]?.path ?? "";
              return `${on(x.id)} (${home && dir.startsWith(home) ? `~${dir.slice(home.length)}` : dir}, ${twins.indexOf(x) + 1})`;
            };
            const phases = () => threads().flatMap(withTabs).map(phase);
            const top = () => urgent(phases());
            const waiting = () => phases().filter((x) => NEEDS_YOU.includes(x)).length;
            const working = () => phases().filter((x) => x === "working").length;
            const menu = (): MenuItem[] =>
              g.projects.length === 1
                ? [
                    { label: "New shell", run: () => void newShell(p().id) },
                    { label: "New thread", run: () => compose(p().id) },
                    "sep",
                    { label: "Remove project…", danger: true, run: () => void removeProject(p().id) },
                  ]
                : [
                    ...g.projects.flatMap((x): MenuItem[] => [
                      { label: `New shell on ${where(x)}`, run: () => void newShell(x.id) },
                      { label: `New thread on ${where(x)}`, run: () => compose(x.id, false) },
                    ]),
                    "sep",
                    ...g.projects.map((x): MenuItem => ({
                      label: `Remove from ${where(x)}…`,
                      danger: true,
                      run: () => void removeProject(x.id),
                    })),
                  ];
            return (
              <div class="project" classList={{hidden: hideEmpty() && !threads().length}}>
                <div class="project-head" onContextMenu={(e) => showMenu(e, menu(), g.name)}>
                  <button
                    class="chev"
                    onClick={() => fold(g.key)}
                    aria-expanded={!collapsed()[g.key]}
                    aria-label={`${collapsed()[g.key] ? "Expand" : "Collapse"} ${g.name}`}
                  >
                    <Icon name={collapsed()[g.key] ? "chev-r" : "chev-d"} size={12} />
                  </button>
                  <span class="project-mark" style={{"--mark":projectColor(p().id)}}><Icon name="folder" size={14}/></span>
                  <button
                    class="project-name"
                    aria-current={st.view === "project" && st.focusProject === p().id ? "page" : undefined}
                    onClick={() => setSt({ focusProject: p().id, view: "project" })}
                    title={p()
                      .repos.map((r) => r.name)
                      .join(", ")}
                  >
                    {g.name}
                  </button>
                  <Show when={waiting()}>
                    <span class="project-now" role="img" aria-label={`${waiting()} waiting on you`} title={`${waiting()} waiting on you`}>
                      <span class={`dot ${phaseDot(top()!)}`} />
                      {waiting()}
                    </span>
                  </Show>
                  <Show when={working()}>
                    <span class="project-now is-working" role="img" aria-label={`${working()} working`} title={`${working()} working`}>
                      <span class="spin" />
                      {working()}
                    </span>
                  </Show>
                  <Show
                    when={machines().length > 1}
                    fallback={
                      <Show when={machineOf(p().id)}>
                        <span class="project-on" title={`On ${machineOf(p().id)}`}>
                          <MachineIcon name={machineOf(p().id)!} /> {machineOf(p().id)}
                        </span>
                      </Show>
                    }
                  >
                    <span class="project-on" title={`On ${machines().join(" and ")}`}>
                      <For each={machines()}>{(name) => <MachineIcon name={name} />}</For>
                    </span>
                  </Show>
                  <span class="project-actions">
                    <button
                      class="icon-btn small"
                      onClick={() => compose(p().id)}
                      title="New thread in this project"
                      aria-label={`New thread in ${g.name}`}
                    >
                      <Icon name="compose" size={14} />
                    </button>
                  </span>
                </div>
                <Show when={!collapsed()[g.key]}>
                  <Show when={threads().length} fallback={<button class="empty-sessions" onClick={() => compose(p().id)}>+ Start a thread</button>}>
                    <ThreadRows section={g.key} rows={threads()}>{s=><SessionRow s={s}/>}</ThreadRows>
                  </Show>
                  <ProjectSettled
                    name={g.name}
                    projects={g.projects}
                    open={!!collapsed()[`settled:${g.key}`]}
                    toggle={() => fold(`settled:${g.key}`)}
                  />
                </Show>
              </div>
            );
          }}
        </For>
        <Show when={!st.projects.length && st.conn === "open"}>
          <div class="hint">Add a folder to start. A project can hold several repos.</div>
        </Show>
        <SettledThreads host={host()} />
        </Show>
      </div>
      </Show>

      <Show when={threadUndo()}>{action=>
        <div class="bulk-threads" role="status">
          <span>{action().label}</span><span class="grow"/>
          <button onClick={undoLatest}><Icon name="undo" size={13}/> Undo</button>
        </div>}
      </Show>
      <Slot name="sidebar.bottom" />
      <SidebarGitHubActivity />
      <Show when={prefs().nav_position === "bottom"}>
        <div class="side-bottom-nav" aria-label="Pages">
          <button classList={{ "side-bottom-link": true, on: st.view === "board" }} onClick={() => setSt("view", "board")} title={title("Tasks", "view.board")} aria-label="Tasks">
            <Icon name="board" size={16} />
            <Show when={boardBadge()}><span class="nav-mini-count">{boardBadge()}</span></Show>
          </button>
          <button classList={{ "side-bottom-link": true, on: st.view === "forge" }} onClick={() => setSt("view", "forge")} title={title("Code review", "view.forge")} aria-label="Code review">
            <Icon name="forge" size={16} />
            <Show when={forgeBadge()}><span class="nav-mini-count">{forgeBadge()}</span></Show>
          </button>
          <button classList={{ "side-bottom-link": true, on: st.view === "wiki" }} onClick={() => setSt("view", "wiki")} title={title("LLM Wiki", "view.wiki")} aria-label="LLM Wiki">
            <Icon name="wiki" size={16} />
          </button>
          <button classList={{ "side-bottom-link": true, on: st.view === "skills" }} onClick={() => setSt("view", "skills")} title="Skills" aria-label="Skills">
            <Icon name="skills" size={16} />
          </button>
          <For each={pluginViews()}>
            {(v) => (
              <button classList={{ "side-bottom-link": true, on: st.view === viewKey(v) }} onClick={() => setSt("view", viewKey(v))} title={v.title} aria-label={v.title}>
                <Icon name={v.icon} size={16} />
              </button>
            )}
          </For>
        </div>
      </Show>
      <Footer />
    </nav>
  );
}
