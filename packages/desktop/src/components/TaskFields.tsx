import { For, Show, createResource } from "solid-js";
import type { BoardTask, TaskProperties } from "@saturn/protocol";
import { call, st } from "../state.ts";
import { Icon } from "../ui/Icon.tsx";

export const priorities = ["urgent", "high", "medium", "low"];
export const types = ["task", "feature", "improvement", "bug"];
export const capital = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);
export function color(name: string) {
  let index = 0;
  for (const ch of name) index = (index * 31 + ch.charCodeAt(0)) >>> 0;
  return ["#a58aef", "#fa9a58", "#28b886", "#ec677f", "#419afa", "#d5a027", "#1bbabb"][index % 7];
}
export function localDate(d = new Date()) {
  return [d.getFullYear(), String(d.getMonth() + 1).padStart(2, "0"), String(d.getDate()).padStart(2, "0")].join("-");
}
export function StatusChip(p: { name: string }) {
  return (
    <i class="task-status" data-status={p.name} aria-hidden="true">
      <Show when={p.name === "done"}>
        <Icon name="check" size={11} />
      </Show>
    </i>
  );
}
export function PriorityIcon(p: { value?: string | null }) {
  const level = () => priorities.indexOf(p.value === "normal" ? "medium" : (p.value ?? ""));
  return (
    <span class="priority-icon" data-level={level()} aria-hidden="true">
      <For each={[1, 2, 3, 4]}>
        {(i) => <i style={{ height: 2 + 2 * i + "px", opacity: level() >= 0 && i <= 4 - level() ? 1 : 0.23 }} />}
      </For>
    </span>
  );
}
export function TypeIcon(p: { value?: string | null }) {
  return (
    <span data-kind={p.value || "task"} class="type-icon" title={capital(p.value || "task")}>
      <Icon
        name={p.value === "bug" ? "bug" : p.value === "feature" ? "sparkle" : p.value === "improvement" ? "up" : "task"}
        size={13}
      />
    </span>
  );
}
export function TaskTags(p: { task: BoardTask }) {
  const title = () => (p.task.priority ? capital(p.task.priority) + " priority" : "No priority");
  return (
    <>
      <span class="task-priority" title={title()} role="img" aria-label={title()}>
        <PriorityIcon value={p.task.priority} />
      </span>
      <For each={p.task.labels}>
        {(label) => (
          <span class="task-tag">
            <i style={{ background: color(label) }} />
            {label}
          </span>
        )}
      </For>
      <Show when={p.task.module}>
        {(name) => (
          <span class="task-tag">
            <Icon name="cube" size={12} />
            {name()}
          </span>
        )}
      </Show>
      <Show when={p.task.due}>
        {(d) => (
          <span
            class="task-tag"
            classList={{ overdue: d() < localDate() && p.task.column !== "done" }}
            title={"Due " + d()}
          >
            <Icon name="calendar" size={11} />
            {new Date(d() + "T12:00:00").toLocaleDateString(undefined, { month: "short", day: "numeric" })}
          </span>
        )}
      </Show>
    </>
  );
}

type Initial = { [K in keyof TaskProperties]: TaskProperties[K] | null };
export function TaskFields(p: {
  value: Initial;
  project: string;
  update: (patch: TaskProperties) => void;
  fresh?: boolean;
}) {
  const modules = () => [
    ...new Set(
      st.board
        .filter((t) => t.projectId === p.project)
        .map((t) => t.module)
        .filter(Boolean),
    ),
  ];
  const id = p.fresh ? "new-modules" : "known-modules";
  return (
    <div class="task-fields">
      <label class="field">
        <span class="field-title">
          <TypeIcon value={p.value.workType} />
          Type
        </span>
        <select value={p.value.workType || "task"} onChange={(e) => p.update({ workType: e.currentTarget.value })}>
          <For each={types}>{(type) => <option value={type}>{capital(type)}</option>}</For>
        </select>
      </label>
      <label class="field">
        <span class="field-title">
          <PriorityIcon value={p.value.priority} />
          Priority
        </span>
        <select value={p.value.priority ?? ""} onChange={(e) => p.update({ priority: e.currentTarget.value })}>
          <option value="">None</option>
          <For each={priorities}>{(priority) => <option value={priority}>{capital(priority)}</option>}</For>
        </select>
      </label>
      <label class="field">
        <span class="field-title">
          <Icon name="calendar" size={14} />
          Due date
        </span>
        <input type="date" value={p.value.due ?? ""} onChange={(e) => p.update({ due: e.currentTarget.value })} />
      </label>
      <label class="field">
        <span class="field-title">
          <Icon name="cube" size={14} />
          Area
        </span>
        <input
          maxlength="80"
          list={id}
          placeholder="Add area"
          value={p.value.module ?? ""}
          onChange={(e) => p.update({ module: e.currentTarget.value.trim() })}
        />
      </label>
      <datalist id={id}>
        <For each={modules()}>{(m) => <option value={m!} />}</For>
      </datalist>
      <label class="field wide">
        <span class="field-title">
          <Icon name="tag" size={14} />
          Labels
        </span>
        <input
          placeholder="Separate with commas"
          value={p.value.labels?.join(", ") ?? ""}
          onChange={(e) =>
            p.update({
              labels: e.currentTarget.value
                .split(",")
                .map((s) => s.trim())
                .filter(Boolean),
            })
          }
        />
      </label>
    </div>
  );
}

export function TaskHistory(p: { task: BoardTask }) {
  const [history] = createResource(
    () => [p.task.ref, p.task.updatedAt] as const,
    async ([ref]) => {
      try {
        return await call("board.history", { ref });
      } catch {
        return null;
      }
    },
  );
  return (
    <div class="task-history">
      <Show when={history.loading}>Loading history…</Show>
      <Show when={history() === null}>Could not load history.</Show>
      <For each={history()}>
        {(entry) => (
          <article>
            <time>{new Date(entry.at).toLocaleString()}</time>
            {/* The daemon stores the original field label in history entries. */}
            <For each={entry.changes}>{(text) => <div>{text.replace(/^Module · /, "Area · ")}</div>}</For>
          </article>
        )}
      </For>
      <Show when={history()?.length === 0}>
        <p class="muted">No changes recorded in Saturn yet.</p>
      </Show>
      <Show when={p.task.created}>
        <small>Created {p.task.created}</small>
      </Show>
    </div>
  );
}
