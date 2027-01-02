import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { colors, projectColor, setProjectColor } from "../projectColors.ts";
import { call, localProjects, setSt, st, toast } from "../state.ts";
import { Icon } from "../ui/Icon.tsx";

export function Swatches(p: { value: string; choose: (index: number) => void }) {
  return (
    <div class="space-swatches" role="group" aria-label="Project color">
      <For each={colors}>
        {([name, color], i) => (
          <button
            type="button"
            aria-label={"Use " + name}
            title={name}
            aria-pressed={p.value === color}
            style={{ background: color }}
            onClick={() => p.choose(i())}
          />
        )}
      </For>
    </div>
  );
}

export function NewProject(p: { initial?: string; close: () => void; created: (id: string) => void }) {
  const [name, setName] = createSignal(p.initial ?? "");
  const [color, setColor] = createSignal(0);
  const [paths, setPaths] = createSignal<string[]>([]);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const folder = async () => {
    const dirs = await window.saturnHost?.pickFolder();
    if (!dirs?.length) return;
    setPaths(dirs);
    if (!name().trim()) setName(dirs[0].split(/[\\/]/).filter(Boolean).pop() ?? "");
  };
  const submit = async (e: SubmitEvent) => {
    e.preventDefault();
    if (!name().trim() || busy()) return;
    setBusy(true);
    setError("");
    try {
      const created = await call("projects.create", { name: name().trim(), paths: paths() });
      setProjectColor(created.id, color());
      setSt("focusProject", created.id);
      p.created(created.id);
      toast("Created " + created.name);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  };
  let modal!: HTMLDialogElement;
  onMount(() => modal.showModal());
  return (
    <dialog
      ref={modal}
      class="project-dialog project-create"
      aria-labelledby="create-heading"
      data-escape="self"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy()) p.close();
      }}
      onClick={(e) => {
        if (e.target === modal && !busy()) p.close();
      }}
    >
      <form onSubmit={submit} style={{ "--space": colors[color()][1] }}>
        <div class="project-dialog-head">
          <span class="space-icon">
            <Icon name="folder" />
          </span>
          <h2 id="create-heading">New project</h2>
          <span class="grow" />
          <button type="button" class="icon-btn" disabled={busy()} aria-label="Close" onClick={p.close}>
            <Icon name="x" />
          </button>
        </div>
        <label class="field">
          <span>Project name</span>
          <input
            autofocus
            required
            maxlength="80"
            placeholder="My project"
            value={name()}
            disabled={busy()}
            onInput={(e) => {
              setName(e.currentTarget.value);
              setError("");
            }}
          />
        </label>
        <div class="project-color-row">
          Project color
          <Swatches value={colors[color()][1]} choose={setColor} />
        </div>
        <div class="folder-choice">
          <Show
            when={paths().length}
            fallback={
              <>
                <strong>New workspace</strong>
                <p>
                  Saturn creates an empty folder in its data directory for chats and agents. No Git repository required.
                </p>
                <button type="button" class="btn" disabled={busy()} onClick={folder}>
                  <Icon name="folder" size={14} />
                  Use existing folder
                </button>
              </>
            }
          >
            <strong>Existing folders</strong>
            <For each={paths()}>{(path) => <p>{path}</p>}</For>
            <button type="button" class="btn" disabled={busy()} onClick={() => setPaths([])}>
              Use new workspace
            </button>
          </Show>
        </div>
        <Show when={error()}>
          <div role="alert" class="bad">
            {error()}
          </div>
        </Show>
        <div class="modal-actions">
          <button type="button" class="btn" disabled={busy()} onClick={p.close}>
            Cancel
          </button>
          <button type="submit" class="btn primary" disabled={!name().trim() || busy()}>
            <Icon name="plus" size={14} />
            Create project
          </button>
        </div>
      </form>
    </dialog>
  );
}

export function ProjectPicker(p: { id: string; pick: (id: string) => void }) {
  const [mode, setMode] = createSignal<"list" | "create">();
  const [query, setQuery] = createSignal("");
  const current = () => localProjects().find((x) => x.id === p.id)?.name ?? "All projects";
  const choices = createMemo(() => {
    const counts = new Map<string, number>();
    for (const t of st.board) counts.set(t.projectId, (counts.get(t.projectId) ?? 0) + 1);
    return [
      { name: "All projects", id: "", count: st.board.length },
      ...localProjects().map((x) => ({ name: x.name, id: x.id, count: counts.get(x.id) ?? 0 })),
    ].filter((x) => x.name.toLowerCase().includes(query().toLowerCase().trim()));
  });
  let trigger!: HTMLButtonElement;
  const close = () => {
    setQuery("");
    setMode(undefined);
    trigger.focus();
  };
  const choose = (id: string) => {
    p.pick(id);
    close();
  };
  function List() {
    let menu!: HTMLDialogElement;
    onMount(() => {
      const pos = trigger.getBoundingClientRect();
      menu.style.left = Math.max(8, Math.min(pos.left, innerWidth - 322)) + "px";
      menu.style.top = Math.max(8, Math.min(pos.bottom + 5, innerHeight - 400)) + "px";
      menu.showModal();
    });
    return (
      <dialog
        ref={menu}
        class="project-dialog project-list"
        data-escape="self"
        aria-label="Switch project"
        onClick={(e) => {
          if (e.target === menu) close();
        }}
        onCancel={(e) => {
          e.preventDefault();
          close();
        }}
        onKeyDown={(e) => {
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          const nodes = Array.from(menu.querySelectorAll<HTMLElement>("input,button"));
          const index = nodes.indexOf(document.activeElement as HTMLElement);
          nodes[(index + (e.key === "ArrowDown" ? 1 : -1) + nodes.length) % nodes.length].focus();
        }}
      >
        <div class="project-options">
          <label class="task-search">
            <Icon name="search" size={14} />
            <input
              autofocus
              aria-label="Find project"
              placeholder="Find project"
              value={query()}
              onInput={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && choices().length) {
                  e.preventDefault();
                  choose(choices()[0].id);
                }
              }}
            />
          </label>
          <div class="project-choices">
            <For each={choices()} fallback={<p class="hint">No matching projects</p>}>
              {(x) => (
                <button aria-pressed={p.id === x.id} onClick={() => choose(x.id)}>
                  <span aria-hidden="true" class="space-icon" style={{ background: projectColor(x.id) }}>
                    {x.id ? x.name.slice(0, 1).toUpperCase() : <Icon name="overview" size={14} />}
                  </span>
                  <span class="project-option-name">{x.name}</span>
                  <small aria-hidden="true">{x.count}</small>
                  <Show when={p.id === x.id}>
                    <Icon name="check" size={14} />
                  </Show>
                </button>
              )}
            </For>
          </div>
          <button class="create-project-link" onClick={() => setMode("create")}>
            <Icon name="plus" />
            New project
          </button>
        </div>
      </dialog>
    );
  }
  return (
    <div class="task-project">
      <button
        class="project-trigger"
        ref={trigger}
        aria-haspopup="dialog"
        aria-expanded={mode() === "list"}
        aria-label={"Switch project, " + current()}
        onClick={() => {
          setQuery("");
          setMode("list");
        }}
      >
        <span class="space-icon" style={{ background: projectColor(p.id) }}>{p.id ? current().slice(0, 1).toUpperCase() : <Icon name="overview" />}</span>
        <span class="project-option-name">{current()}</span>
        <Icon name="updown" size={14} />
      </button>
      <button class="icon-btn" aria-label="New project" title="New project" onClick={() => setMode("create")}>
        <Icon name="plus" size={15} />
      </button>
      <Show when={mode() === "list"}>
        <List />
      </Show>
      <Show when={mode() === "create"}>
        <NewProject initial={query().trim()} close={close} created={choose} />
      </Show>
    </div>
  );
}
