import { For, Show, createMemo, createResource, createSignal, onMount, onCleanup } from "solid-js";
import type { ForgeItem, ForgeReviewer } from "@saturn/protocol";
import { call, toast } from "../state.ts";
import {
  changeBatches,
  emptySelection,
  isSelected,
  selectionChanges,
  toggleSelection,
} from "../t3/pullRequestSelection.ts";
import { Icon } from "../ui/Icon.tsx";

const key = (r: ForgeReviewer) => (r.team ? "team:" : "user:") + r.login.toLowerCase();
const label = (r: ForgeReviewer) => (r.team ? "Team · " + r.login : "@" + r.login);
export function Reviewers(p: { item: ForgeItem; reviewers: ForgeReviewer[]; refresh: () => Promise<unknown> }) {
  const [open, setOpen] = createSignal(false);
  return (
    <>
      <button
        class="btn"
        onClick={() => setOpen(true)}
        aria-label="Manage reviewers"
        title="Request or remove reviewers"
      >
        <Icon name="plus" size={13} />
        Reviewers {p.reviewers.length || ""}
      </button>
      <For each={p.reviewers}>
        {(r) => (
          <button class="reviewer-tag" title={r.name ?? r.login} onClick={() => setOpen(true)}>
            {label(r)}
          </button>
        )}
      </For>
      <Show when={open()}>
        <Picker {...p} close={() => setOpen(false)} />
      </Show>
    </>
  );
}
function Picker(p: {
  item: ForgeItem;
  reviewers: ForgeReviewer[];
  refresh: () => Promise<unknown>;
  close: () => void;
}) {
  let dialog!: HTMLDialogElement;
  const ref = { forge: p.item.forge, repo: p.item.repo, number: p.item.number };
  const [query, setQuery] = createSignal("");
  const [draft, setDraft] = createSignal(emptySelection<ForgeReviewer>());
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [people] = createResource(() => call("forge.reviewerCandidates", ref));
  const current = createMemo(() => new Set(p.reviewers.map(key)));
  const changes = createMemo(() => selectionChanges(draft(), (id) => current().has(id)));
  const matches = createMemo(() => {
    const q = query().trim().toLowerCase().replace(/^@/, "");
    const candidates = new Map<string, ForgeReviewer>();
    const add = (r: ForgeReviewer) => {
      if (!r.team && r.login.toLowerCase() === p.item.author?.toLowerCase()) return;
      if (!candidates.has(key(r))) candidates.set(key(r), r);
    };
    p.reviewers.forEach(add);
    for (const { item } of draft().values()) add(item);
    if (!people.error) people()?.candidates.forEach(add);
    if (q && /^[a-z0-9._-]+$/.test(q) && !people.loading && !candidates.has("team:" + q))
      add({ login: q, team: false, name: "Request by username" });
    return [...candidates.values()].filter((r) => (r.login + " " + (r.name ?? "")).toLowerCase().includes(q));
  });
  async function save() {
    if (busy()) return;
    const { add, remove } = changes();
    setBusy(true);
    setError("");
    try {
      for (const requested of [true, false]) {
        for (const batch of changeBatches(requested ? add : remove)) {
          await call("forge.setReviewers", {
            ...ref,
            requested,
            reviewers: batch.map(({ team, login }) => ({ team, login })),
          });
          setDraft((prev) => {
            const next = new Map(prev);
            for (const r of batch) next.delete(key(r));
            return next;
          });
        }
      }
      await p.refresh();
      toast("Updated reviewers for #" + ref.number);
      p.close();
    } catch (e) {
      setError(String(e));
      await p.refresh().catch(() => {});
    } finally {
      setBusy(false);
    }
  }
  onMount(() => dialog.showModal());
  onCleanup(() => dialog.close());
  return (
    <dialog
      ref={dialog}
      class="reviewer-picker"
      aria-label="Reviewers"
      data-escape="self"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy()) p.close();
      }}
    >
      <header>
        <strong>Reviewers</strong>
        <span class="muted">
          {ref.repo} #{ref.number}
        </span>
      </header>
      <input
        autofocus
        type="search"
        placeholder="Find people or teams, or enter a username"
        aria-label="Find reviewers"
        value={query()}
        onInput={(e) => setQuery(e.currentTarget.value)}
      />
      <div class="reviewer-list">
        <For each={matches()}>
          {(r) => (
            <label>
              <input
                type="checkbox"
                disabled={busy()}
                aria-label={label(r)}
                checked={isSelected(draft(), key(r), current().has(key(r)))}
                onChange={() => setDraft((prev) => toggleSelection(prev, key(r), r, current().has(key(r))))}
              />
              <strong>{label(r)}</strong>
              <small>{r.name !== r.login ? r.name : ""}</small>
            </label>
          )}
        </For>
        <Show when={people.loading}>
          <p class="hint">Loading reviewers…</p>
        </Show>
        <Show when={!people.loading && !matches().length}>
          <p class="hint">No matches. The PR author cannot review their own changes.</p>
        </Show>
        <Show when={people.error || people()?.warnings.length}>
          <p class="hint" title={String(people.error ?? people()?.warnings.join("\n"))}>
            Some suggestions are unavailable. You can still enter an exact username.
          </p>
        </Show>
      </div>
      <Show when={changes().add.length}>
        <p class="reviewer-changes">Request · {changes().add.map(label).join(", ")}</p>
      </Show>
      <Show when={changes().remove.length}>
        <p class="reviewer-changes">Remove · {changes().remove.map(label).join(", ")}</p>
      </Show>
      <Show when={error()}>
        <div role="alert" class="notice bad">
          {error()}
        </div>
      </Show>
      <footer>
        <span class="muted">
          {changes().add.length} to request · {changes().remove.length} to remove
        </span>
        <button class="btn" onClick={p.close} disabled={busy()}>
          Cancel
        </button>
        <button
          class="btn primary"
          disabled={busy() || (!changes().add.length && !changes().remove.length)}
          onClick={() => void save()}
        >
          {busy() ? "Saving…" : "Save reviewers"}
        </button>
      </footer>
    </dialog>
  );
}
