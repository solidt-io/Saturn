import { PageTitle } from "../ui/Icon.tsx";
import { For, Show, createMemo, createSignal, onMount, onCleanup } from "solid-js";
import type { Design, Result } from "@saturn/protocol";
import { call, currentProject, focusedId, machineName, openSession, st } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { mergeDesign, resolveProposal } from "@saturn/protocol/design";
import { setHandoff } from "../snapshots.ts";
import { VisualCanvas } from "./VisualCanvas.tsx";

import { designPrompt, preview } from "@saturn/protocol/preview";

const drafts = new Map<string, { base: Design; draft: Design; proposal?: number }>();
export function DesignCanvas(p: { back: () => void }) {
  const [project, setProject] = createSignal(currentProject()?.id ?? "");
  const [doc, setDoc] = createSignal<Design>();
  const [history, setHistory] = createSignal<number[]>([]);
  const [proposals, setProposals] = createSignal<Result<"design.proposals">>([]);
  const [proposal, setProposal] = createSignal<number>();
  const [conflict, setConflict] = createSignal(false);
  const reviewing = () => history().length > 0 || proposal() !== undefined;
  const locked = () => busy() || reviewing();
  const [dirty, setDirty] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [draw, setDraw] = createSignal(true);
  const [agent, setAgent] = createSignal(focusedId() ?? "");
  const [mode, setMode] = createSignal("Visual");
  const [stroke, setStroke] = createSignal<[number, number][]>([]);
  const chats = () => Object.values(st.sessions).filter((s) => s.projectId === project() && s.view === "chat" && !s.archived);
  const target = () => chats().find((s) => s.id === agent()) ?? chats()[0];
  const html = createMemo(() => doc()?.html ?? ""),
    css = createMemo(() => doc()?.css ?? "");
  const [selectedId, setSelectedId] = createSignal<string>();
  const output = createMemo(() => preview(html(), css(), selectedId()));
  const ids = createMemo(() => [...new Set([...output().ids, ...Object.keys(doc()?.purposes ?? {})])]);
  let base: Design | undefined;
  let token = 0,
    reading = false,
    alive = true;
  function edit(patch: Partial<Design>, accepted = drafts.get(project())?.proposal) {
    if (!doc() || locked()) return;
    const next = { ...doc()!, ...patch };
    setDoc(next);
    setDirty(true);
    drafts.set(project(), { base: base!, draft: next, proposal: accepted });
  }
  async function refresh() {
    if (reading || !project() || locked()) return;
    const seq = token,
      id = project();
    reading = true;
    try {
      const next = await call("design.read", { projectId: id, version: doc()?.version });
      if (!alive || seq !== token || busy() || stroke().length) return;
      if (!next) {
        if (!dirty()) setError("");
        return;
      }
      if (dirty()) {
        const merged = mergeDesign(base!, doc()!, next);
        if (!merged) {
          setError("Conflicting edits. Your draft is kept here. Copy your changes before reloading.");
          return;
        }
        base = next;
        edit(merged);
      } else {
        base = next;
        setDoc(next);
      }
      setError("");
    } catch (e) {
      if (seq === token) setError((e as Error).message);
    } finally {
      if (seq === token) reading = false;
    }
  }
  function load(id: string) {
    token++;
    reading = false;
    setHistory([]);
    setProposal(undefined);
    setProposals([]);
    setProject(id);
    base = drafts.get(id)?.base;
    setDoc(drafts.get(id)?.draft);
    setDirty(!!doc());
    setStroke([]);
    setError("");
    void refresh();
  }
  async function reviewProposal(selected?: number) {
    if (busy() || dirty() || !base || stroke().length) return;
    token++;
    reading = false;
    setBusy(true);
    try {
      const projectId = project();
      const items = selected ? proposals() : await call("design.proposals", { projectId });
      if (!items.length) throw new Error("No design proposals yet.");
      const id = selected ?? items[0].id;
      const candidate = await call("design.preview", { projectId, proposal: id });
      const merged = await resolveProposal(candidate, base, (revision) => call("design.read", { projectId, revision }).catch(() => null));
      setProposals(items);
      setProposal(id);
      setConflict(!merged);
      setDoc(merged ?? candidate);
      setError("");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  async function dismiss() {
    const id = proposal();
    if (!id || busy()) return;
    setBusy(true);
    try {
      await call("design.dismiss", { projectId: project(), proposal: id });
      setBusy(false);
      finishReview(false);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  async function inspect(revision?: number) {
    if (busy() || dirty() || !base || stroke().length) return;
    token++;
    reading = false;
    setBusy(true);
    try {
      const versions = revision ? history() : await call("design.history", { projectId: project() });
      if (!versions.length) throw new Error("No earlier revisions are available.");
      const prior = await call("design.read", { projectId: project(), revision: revision ?? versions[0] });
      if (!prior) throw new Error("Revision unavailable.");
      setHistory(versions);
      setDoc(prior);
      setError("");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  function finishReview(restore: boolean) {
    if (busy() || !base || !reviewing()) return;
    const prior = doc()!;
    const accepted = proposal();
    setDoc(base);
    setHistory([]);
    setProposal(undefined);
    setError("");
    if (restore) edit({ ...prior, version: base.version }, accepted);
    else void refresh();
  }
  async function reload() {
    if (
      dirty() &&
      !(await confirmSheet({
        title: "Discard design draft?",
        body: "Load the last saved design from the project machine.",
        ok: "Discard",
        danger: true,
      }))
    )
      return;
    drafts.delete(project());
    load(project());
  }
  async function save() {
    if (!doc() || locked()) return false;
    if (!dirty()) return true;
    token++;
    reading = false;
    setBusy(true);
    try {
      const saved = await call("design.save", { projectId: project(), proposal: drafts.get(project())?.proposal, ...doc()! });
      drafts.delete(project());
      base = saved;
      setDoc(saved);
      setDirty(false);
      setError("");
      return true;
    } catch (e) {
      setError((e as Error).message);
      return false;
    } finally {
      setBusy(false);
    }
  }
  async function ask() {
    const s = target();
    if (!s || !(await save()) || !alive) return;
    setHandoff({
      sid: s.id,
      files: [],
      text: designPrompt(String(doc()?.version)) || "Use design_read and design_propose to prepare a new design for this project.",
    });
    openSession(s.id);
  }
  onMount(() => {
    load(project());
    const timer = setInterval(() => void refresh(), 2500);
    onCleanup(() => {
      alive = false;
      clearInterval(timer);
    });
  });
  let frame!: HTMLDivElement;
  const [scale, setScale] = createSignal(1);
  onMount(() => {
    const observer = new ResizeObserver(() => {
      if (frame.clientWidth > 0) setScale(frame.clientWidth / 1200);
    });
    observer.observe(frame);
    onCleanup(() => observer.disconnect());
  });
  function point(e: PointerEvent): [number, number] {
    const r = frame.getBoundingClientRect();
    return [
      Math.max(0, Math.min(1200, Math.round(((e.clientX - r.left) * 1200) / r.width))),
      Math.max(0, Math.min(800, Math.round(((e.clientY - r.top) * 800) / r.height))),
    ];
  }
  return (
    <div class="page design-page">
      <div class="page-head">
        <button class="btn" onClick={p.back}>
          ← Back to session
        </button>
        <PageTitle icon="canvas">Design</PageTitle>
        <select aria-label="Design project" disabled={busy()} value={project()} onChange={(e) => load(e.currentTarget.value)}>
          <For each={st.projects}>
            {(pr) => (
              <option value={pr.id}>
                {machineName(pr.id)} · {pr.name}
              </option>
            )}
          </For>
        </select>
        <button class="btn" disabled={locked() || dirty() || !doc()} onClick={() => reviewProposal()}>
          Proposals
        </button>
        <button class="btn" disabled={locked() || dirty() || !doc()?.version} onClick={() => inspect()}>
          History
        </button>
        <span class="muted">{reviewing() ? "Preview" : dirty() ? "Unsaved draft" : "Revision " + (doc()?.version ?? "…")}</span>
        <button class="btn" disabled={locked()} onClick={reload}>
          Reload
        </button>
        <button class="btn primary" disabled={!dirty() || busy()} onClick={save}>
          Save design
        </button>
      </div>
      <Show when={proposal()}>
        <div class="design-bar">
          <select aria-label="Design proposal" disabled={busy()} onChange={(e) => reviewProposal(Number(e.currentTarget.value))}>
            <For each={proposals()}>
              {(item) => (
                <option value={item.id} selected={item.id === proposal()}>
                  #{item.id} · {st.sessions[item.session]?.title ?? item.session} · based on revision {item.version}
                </option>
              )}
            </For>
          </select>
          <button class="btn" disabled={busy()} onClick={() => finishReview(false)}>
            Back to latest
          </button>
          <button class="btn" disabled={busy()} onClick={dismiss}>
            Dismiss proposal
          </button>
          <button class="btn primary" disabled={busy() || conflict()} onClick={() => finishReview(true)}>
            Use as draft
          </button>
        </div>
        <Show when={conflict()}>
          <div role="alert">
            This proposal could not be merged with the current design. Ask the agent to read the latest revision and propose again.
          </div>
        </Show>
      </Show>
      <Show when={history().length}>
        <div class="design-bar">
          <select aria-label="Archived revision" disabled={busy()} onChange={(e) => inspect(Number(e.currentTarget.value))}>
            <For each={history()}>
              {(v) => (
                <option value={v} selected={doc()?.version === v}>
                  Revision {v}
                </option>
              )}
            </For>
          </select>
          <span class="muted">Read only · Save the restored draft to publish it.</span>
          <button class="btn" disabled={busy()} onClick={() => finishReview(false)}>
            Back to latest
          </button>
          <button class="btn primary" disabled={busy()} onClick={() => finishReview(true)}>
            Restore as draft
          </button>
        </div>
      </Show>
      <Show when={error()}>
        <div role="alert">{error()}</div>
      </Show>
      <div class="design-work" classList={{ "visual-active": mode() === "Visual" }}>
        <div>
          <div class="design-bar" classList={{ hidden: mode() === "Visual" }}>
            <button class="btn" disabled={locked()} aria-pressed={draw() && !reviewing()} onClick={() => setDraw(!draw())}>
              {draw() && !reviewing() ? "Drawing on" : "Drawing off"}
            </button>
            <button class="btn" disabled={!doc()?.strokes.length || locked()} onClick={() => edit({ strokes: doc()!.strokes.slice(0, -1) })}>
              Undo stroke
            </button>
            <span class="grow" />
            <span class="muted">1200 × 800</span>
          </div>
          <div class="design-frame" ref={frame} classList={{ hidden: mode() === "Visual" }}>
            <iframe sandbox="" tabindex="-1" title="Design preview" srcdoc={output().source} style={{ transform: "scale(" + scale() + ")" }} />
            <svg
              aria-label="Sketch"
              viewBox="0 0 1200 800"
              style={{ "pointer-events": draw() && !locked() ? "auto" : "none" }}
              onPointerDown={(e) => {
                if (!doc() || locked() || !e.isPrimary || e.button !== 0) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                setStroke([point(e)]);
              }}
              onPointerMove={(e) => {
                if (!stroke().length || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
                const pt = point(e),
                  last = stroke().at(-1)!;
                if (Math.hypot(pt[0] - last[0], pt[1] - last[1]) >= 2) setStroke((prev) => [...prev, pt]);
              }}
              onPointerCancel={() => setStroke([])}
              onPointerUp={(e) => {
                if (!stroke().length || !e.isPrimary) return;
                edit({ strokes: [...doc()!.strokes, [...stroke(), point(e)]] });
                setStroke([]);
              }}
            >
              <For each={[...(doc()?.strokes ?? []), stroke()]}>
                {(line) => (
                  <polyline points={line.join(" ")} fill="none" stroke="#6751e8" stroke-width="4" stroke-linecap="round" stroke-linejoin="round" />
                )}
              </For>
            </svg>
          </div>
          <Show when={mode() === "Visual"}>
            <VisualCanvas doc={doc} locked={locked} edit={edit} onSelect={setSelectedId} onAdvanced={() => setMode("HTML")} />
          </Show>
          <div class="design-bar">
            <Show when={target()} fallback={<span class="muted">Open a chat in this project to send a design.</span>}>
              <select aria-label="Design agent" value={target()?.id} onChange={(e) => setAgent(e.currentTarget.value)}>
                <For each={chats()}>{(s) => <option value={s.id}>{s.title}</option>}</For>
              </select>
              <button class="btn" disabled={locked() || !doc()} onClick={ask}>
                Add to chat
              </button>
            </Show>
          </div>
        </div>
        <div class="design-source" classList={{ hidden: mode() === "Visual" }}>
          <div class="design-bar">
            <For each={["Visual", "HTML", "CSS", "Purpose"]}>
              {(m) => (
                <button class="btn" aria-pressed={mode() === m} onClick={() => setMode(m)}>
                  {m}
                </button>
              )}
            </For>
          </div>
          <Show
            when={mode() === "Purpose"}
            fallback={
              <textarea
                class="code"
                aria-label="Design source"
                disabled={locked() || !doc()}
                spellcheck={false}
                placeholder={mode() === "HTML" ? '<button id="save">Save</button>' : "#save { padding: 12px; }"}
                value={mode() === "HTML" ? html() : css()}
                onInput={(e) => edit(mode() === "HTML" ? { html: e.currentTarget.value } : { css: e.currentTarget.value })}
              />
            }
          >
            <p class="hint">Give each HTML element an id to describe its behavior here.</p>
            <For each={ids()}>
              {(id) => (
                <label>
                  #{id} {!output().ids.includes(id) ? "(missing)" : output().duplicates.has(id) ? "(duplicate id)" : ""}
                  <textarea
                    aria-label={"Purpose of " + id}
                    onFocus={() => setSelectedId(id)}
                    onBlur={() => setSelectedId(undefined)}
                    disabled={locked()}
                    value={Object.hasOwn(doc()!.purposes, id) ? doc()!.purposes[id] : ""}
                    onInput={(e) => {
                      const purposes = { ...doc()!.purposes, [id]: e.currentTarget.value };
                      if (!purposes[id]) delete purposes[id];
                      edit({ purposes });
                    }}
                  />
                </label>
              )}
            </For>
          </Show>
        </div>
      </div>
    </div>
  );
}
