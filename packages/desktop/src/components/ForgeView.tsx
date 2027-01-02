import { keyboard } from "../vimMode.ts";
import { createLeader, type Command } from "./Leader.tsx";
import { Reviewers } from "./Reviewers.tsx";
import { For, Show, createMemo, createResource, createSignal, onMount, onCleanup } from "solid-js";
import type { ForgeItem, ForgeRepo } from "@saturn/protocol";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { ago, slugify } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { setReferenceDrag } from "../t3/referenceDrag.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { openLink } from "../browser.ts";

import { Markdown } from "./Markdown.tsx";
import { ReviewDiff } from "./ReviewDiff.tsx";
import { openEditorWindow, setReviewTarget } from "../editors.ts";

const COLUMNS: { kind: ForgeItem["kind"]; title: string; empty: string }[] = [
  { kind: "review", title: "Review requested", empty: "No reviews waiting on you" },
  { kind: "pr", title: "Authored", empty: "No open pull requests" },
  { kind: "issue", title: "Issues assigned", empty: "Nothing assigned to you" },
];

const KIND: Record<ForgeItem["kind"], string> = {
  review: "Review requested",
  pr: "Your pull request",
  issue: "Issue assigned to you",
};

const CI: Record<string, { dot: string; label: string }> = {
  success: { dot: "dot-ok", label: "CI passed" },
  failure: { dot: "dot-bad", label: "CI failed" },
  pending: { dot: "dot-busy", label: "CI running" },
};

const external = openLink;

export function forgeBadge(): number {
  return (st.forge?.items ?? []).filter(
    (i) => i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes")),
  ).length;
}

function CiDot(p: { ci: ForgeItem["ci"] }) {
  return (
    <Show when={p.ci && CI[p.ci]}>
      <span class={`dot ${CI[p.ci!].dot}`} title={CI[p.ci!].label} role="img" aria-label={CI[p.ci!].label} />
    </Show>
  );
}

function sessionFor(repo: ForgeRepo, branch: string | null): string | null {
  if (!repo.projectId || !branch) return null;
  const s = Object.values(st.sessions)
    .filter((x) => !x.archived && x.projectId === repo.projectId && x.branch === branch)
    .sort((a, b) => b.lastActivity - a.lastActivity)[0];
  return s?.id ?? null;
}

async function approve(it: ForgeItem): Promise<void> {
  const user = st.forge?.accounts.find((a) => a.id === it.forge)?.user ?? "you";
  const yes = await confirmSheet({
    title: `Approve #${it.number}?`,
    body: `"${it.title}" in ${it.repo} gets an approving review from ${user}. Everyone on the pull request sees it.`,
    ok: "Approve",
  });
  if (!yes) return;
  const ok = await attempt(call("forge.approve", { forge: it.forge, repo: it.repo, number: it.number }));
  if (ok !== undefined) toast(`Approved #${it.number}`);
}

function startFromIssue(repo: ForgeRepo, it: ForgeItem): void {
  if (!repo.projectId) return;
  setSt({
    seed: {
      projectId: repo.projectId,
      branch: `issue-${it.number}-${slugify(it.title, 32)}`,
      agent: null,
      model: null,
      prompt: `Work on issue #${it.number}: ${it.title}\n${it.url}\n\n`,
      attachments: [],
    },
    composer: true,
  });
}

function Row(p: { it: ForgeItem; on: boolean; pick(): void }) {
  return (
    <button
      classList={{ frow: true, on: p.on, draft: p.it.draft }}
      onClick={p.pick}
      aria-current={p.on}
      draggable
      onDragStart={(e) =>
        setReferenceDrag(e.dataTransfer, {
          kind: "pr",
          label: `${p.it.repo} #${p.it.number}`,
          value: p.it.url || `${p.it.repo}#${p.it.number}`,
        })
      }
    >
      <span class="frow-line">
        <span class="frow-title">{p.it.title}</span>
        <Show when={p.it.additions != null}><span class="plus">+{p.it.additions}</span><span class="minus">−{p.it.deletions}</span></Show>
        <span class="frow-age">{ago(p.it.updatedAt)}</span>
      </span>
      <span class="frow-line">
        <span class="session-meta">
          {p.it.repo} #{p.it.number}
          {p.it.author ? ` · ${p.it.author}` : ""}
          {p.it.draft ? " · Draft" : p.it.review === "approved" ? " · Approved" : p.it.review === "changes" ? " · Changes requested" : ""}
        </span>
        <CiDot ci={p.it.ci} />
      </span>
    </button>
  );
}

const key = (r: ForgeRepo) => r.forge + ":" + r.name;
const itemKey = (i: ForgeItem) => i.forge + ":" + i.repo + "#" + i.number;
const [selected, select] = createSignal("");
type Tab = "summary" | "code" | "timeline" | "commits";
const [tab, setTab] = createSignal<Tab>("summary");
const [filter, setFilter] = createSignal("all");
const [scope, setScope] = createSignal("");
const [query, setQuery] = createSignal("");
const [cloning, setCloning] = createSignal(false);
export function openReviewSummary(item: ForgeItem) {
  const id = itemKey(item);
  if (!st.forge?.items.some((i) => itemKey(i) === id)) {
    toast("This PR is no longer in the inbox.");
    return;
  }
  select(id);
  setFilter("all");
  setScope("");
  setQuery("");
  setTab("summary");
  setSt("view", "forge");
}
async function clone(r: ForgeRepo) {
  setCloning(true);
  const project = await attempt(call("forge.clone", { forge: r.forge, repo: r.name }));
  setCloning(false);
  if (project) {
    toast("Cloned to " + project.repos[0]?.path + " and added " + project.name);
    await refresh(true);
  }
}
async function refresh(force = false) {
  const result = await attempt(call("forge.get", { refresh: force }));
  if (result) setSt("forge", result);
}

function Detail(p: { it: ForgeItem; repo: ForgeRepo }) {
  const it = () => p.it;
  const issue = () => it().kind === "issue";
  const local = () => !!p.repo.projectId;
  const session = () => sessionFor(p.repo, it().branch);
  const ref = { forge: it().forge, repo: it().repo, number: it().number };
  const [busy, setBusy] = createSignal(false);
  const [detail, { refetch }] = createResource(
    () => it().updatedAt + ":" + st.forge?.fetchedAt,
    () => call("forge.detail", ref),
  );
  const [code, setCode] = createSignal(tab() === "code");
  const [page, setPage] = createSignal(0);
  const [diff, { refetch: retry }] = createResource(
    () => (code() && !issue() ? page()+":"+it().updatedAt + ":" + st.forge?.fetchedAt : false),
    async () => {
      if (page()) return call("forge.patch",{...ref,page:page()});
      try { return await call("forge.patch",ref); }
      catch (err) {
        if (!/HTTP 406|diff exceeded|maximum number of files/i.test(String(err))) throw err;
        setPage(1);
        return "";
      }
    },
  );
  const data = () => (detail.error ? undefined : detail());
  function draftReview() {
    if (busy() || !p.repo.projectId) return;
    setSt({seed:{projectId:p.repo.projectId, branch:it().fork ? null : it().branch,
      agent:null,model:null,attachments:[],prompt:"Review "+it().url+" ("+it().title+"). Verify the PR head before reviewing. Discuss findings with me here. Do not edit files or post to GitHub."}, composer:true});
  }
  async function workspace(file?: string, line?: number) {
    if (busy()) return;
    setBusy(true);
    const revision = data();
    const rev = revision?.head;
    const source = it();
    const result = await attempt(call("forge.workspace", ref));
    setBusy(false);
    if (!result) return;
    const { session, head, diff, dirty } = result;
    if (file && rev && rev !== head) {
      toast("This PR changed. Showing the latest revision.");
      file = undefined;
    }
    setSt("sessions", session.id, session);
    openSession(session.id);
    setReviewTarget({
      id: session.id,
      item: source,
      base:result.base,
      head,
      diff,
      dirty,
      file,
      line,
      comments: rev === head ? revision?.comments : undefined,
    });
    openEditorWindow();
  }
  const comments = () => data()?.comments.filter((c) => c.body || c.state?.toUpperCase() !== "COMMENTED");
  const current = () => (issue() && tab() !== "timeline" ? "summary" : tab());
  let pane!: HTMLElement;
  const manageReviewers = () => pane.querySelector<HTMLButtonElement>('[aria-label="Manage reviewers"]')?.click();
  let previousG = 0;
  function showTab(name: Tab) {
    if (name === "code") setCode(true);
    setTab(name);
    queueMicrotask(() => pane.focus({ preventScroll: true }));
  }
  function nextPR(delta: number) {
    const choices = Array.from(pane.closest(".review-page")?.querySelectorAll<HTMLButtonElement>(".frow") ?? []);
    const next = choices[choices.findIndex((el) => el.getAttribute("aria-current") === "true") + delta];
    if (next) {
      next.click();
      next.scrollIntoView({ block: "nearest" });
    }
  }
  const commands = createLeader(() => {
    const list: Command[] = [
      { key: "s", label: "Summary", run: () => showTab("summary") },
      { key: "t", label: "Timeline", run: () => showTab("timeline") },
      { key: "j", label: "Next item", run: () => nextPR(1) },
      { key: "k", label: "Previous item", run: () => nextPR(-1) },
      {
        key: "/",
        label: "Search inbox",
        run: () => pane.closest(".review-page")?.querySelector<HTMLInputElement>(".review-inbox input")?.focus(),
      },
    ];
    if (!issue()) {
      list.push(
        { key: "c", label: "Code", run: () => showTab("code") },
        { key: "m", label: "Commits", run: () => showTab("commits") },
      );
      if (data()) list.push({ key: "r", label: "Manage reviewers", run: manageReviewers });
      if (local()) list.push(
        { key: "o", label: "Open in Saturn", run: () => void workspace() },
        { key: "a", label: "Review with agent", run: draftReview },
      );
    }
    return list;
  });
  const navigate = (e: KeyboardEvent) => {
    if (
      e.defaultPrevented ||
      e.metaKey ||
      e.altKey ||
      e.isComposing ||
      !pane.getClientRects().length ||
      !(e.target instanceof Element)
    )
      return;
    if (
      document.querySelector("dialog[open],[data-popover=open]") ||
      e.target.closest("dialog,[role=dialog],input,textarea,select,[contenteditable=true]")
    )
      return;
    if (e.target !== document.body && !e.target.closest(".review-page")) return;
    if (local() && !issue() && e.altKey === false && e.ctrlKey && e.shiftKey && ["e","a"].includes(e.key.toLowerCase())) {
      e.preventDefault(); e.stopPropagation();
      if (e.key.toLowerCase()==="e") void workspace(); else draftReview();
      return;
    }
    if (!keyboard() || (current() === "code" && !e.target.closest(".review-inbox"))) return;
    if (commands.handle(e)) return;
    const scroll = pane.querySelector(".review-scroll");
    if (e.ctrlKey) {
      if (e.key === "d" || e.key === "u") scroll?.scrollBy(0, ((e.key === "d" ? 1 : -1) * scroll.clientHeight) / 2);
      else return;
    } else if (e.key === "J" || e.key === "K" || (["j", "k"].includes(e.key) && !!e.target.closest(".review-inbox")))
      nextPR(e.key.toLowerCase() === "j" ? 1 : -1);
    else if (e.key === "j" || e.key === "k") scroll?.scrollBy(0, e.key === "j" ? 50 : -50);
    else if (e.key === "g") {
      if (Date.now() - previousG < 1200) scroll?.scrollTo(0, 0);
      previousG = Date.now();
    } else if (e.key === "G") scroll?.scrollTo(0, scroll.scrollHeight);
    else if (e.key === "h" || e.key === "l") {
      const tabs = Array.from(pane.querySelectorAll<HTMLButtonElement>(".review-tabs button"));
      tabs[tabs.findIndex((t) => t.getAttribute("aria-pressed") === "true") + (e.key === "h" ? -1 : 1)]?.click();
    } else if (e.key === "c" && !issue()) showTab("code");
    else if (e.key === "/")
      pane.closest(".review-page")?.querySelector<HTMLInputElement>(".review-inbox input")?.focus();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  onMount(() => {
    document.addEventListener("keydown", navigate, true);
    if (
      keyboard() &&
      !document.activeElement?.matches("input,textarea,select") &&
      !document.querySelector("dialog[open]")
    )
      pane.focus({ preventScroll: true });
  });
  onCleanup(() => document.removeEventListener("keydown", navigate, true));
  return (
    <article class="review-detail" ref={pane} tabindex="-1">
      <commands.Panel />
      <header>
        <div class="review-meta">
          {KIND[it().kind]} · {it().repo} #{it().number} {it().draft ? " · Draft" : ""} {it().fork ? " · Fork" : ""}
          <span class="grow" />
          <button class="btn plain" onClick={() => external(it().url)}>
            Open in browser <Icon name="link" size={12} />
          </button>
        </div>
        <h2>{it().title}</h2>
        <div class="review-meta">
          <strong>{it().author}</strong>
          <Show when={it().branch}>
            <code>{it().branch}</code> → <code>{it().base}</code>
          </Show>
          <Show when={it().additions != null}>
            <span class="plus">+{it().additions}</span>
            <span class="minus">−{it().deletions}</span>
          </Show>
          <Show when={it().ci}>
            <CiDot ci={it().ci} />
            {CI[it().ci!]?.label}
          </Show>
          {it().review === "changes" ? "Changes requested" : it().review === "approved" ? "Approved" : ""}
          <For each={it().labels}>{(label) => <span class="badge">{label}</span>}</For>
        </div>
        <div class="review-actions">
          <Show
            when={local()}
            fallback={
              <button class="btn primary" disabled={cloning()} onClick={() => void clone(p.repo)}>
                {cloning() ? "Cloning…" : "Clone repository"}
              </button>
            }
          >
            <Show
              when={!issue()}
              fallback={
                <button class="btn primary" onClick={() => startFromIssue(p.repo, it())}>
                  Start from issue
                </button>
              }
            >
              <button class="btn primary" title="Review in editor (Ctrl+Shift+E)" disabled={busy()} onClick={() => void workspace()}>
                <Icon name="pencil" size={14} />
                {busy() ? "Opening…" : "Open in Saturn"}
              </button>
              <button class="btn" title="Prepare a private chat draft (Ctrl+Shift+A)" onClick={draftReview}>
                Review with agent
              </button>
              <Show when={session()}>
                {(id) => (
                  <button class="btn" onClick={() => openSession(id())}>
                    Go to session
                  </button>
                )}
              </Show>
            </Show>
          </Show>
          <Show when={!issue() && data()}>
            {(d) => <Reviewers item={it()} reviewers={d().reviewers ?? []} refresh={async () => refetch()} />}
          </Show>
          <Show when={it().kind === "review"}>
            <button class="btn" onClick={() => void approve(it())}>
              Approve…
            </button>
          </Show>
        </div>
      </header>
      <nav class="review-tabs" aria-label="Review sections">
        <For each={["summary", "code", "timeline", "commits"] as const}>
          {(name) => (
            <Show when={!issue() || name === "summary" || name === "timeline"}>
              <button aria-pressed={name === current()} onClick={() => showTab(name)}>
                {{ summary: "Summary", code: "Code", timeline: "Timeline", commits: "Commits" }[name]}
                {name === "timeline"
                  ? " " + (comments()?.length ?? "")
                  : name === "commits"
                    ? " " + (data()?.commits.length ?? "")
                    : ""}
              </button>
            </Show>
          )}
        </For>
      </nav>
      <Show when={current() !== "code"}>
        <div class="review-scroll">
          <Show when={detail.loading}>
            <p class="hint">Loading review…</p>
          </Show>
          <Show when={detail.error}>
            <div class="notice bad">
              {String(detail.error)}{" "}
              <button class="btn" onClick={() => void refetch()}>
                Retry
              </button>
            </div>
          </Show>
          <For each={data()?.warnings}>{(msg) => <div class="notice bad">{msg}</div>}</For>
          <Show when={data()}>
            {(d) => (
              <>
                <Show when={current() === "summary"}>
                  <section class="review-note">
                    <div class="review-meta">
                      <strong>{it().author}</strong> updated {ago(it().updatedAt)}
                    </div>
                    <div class="review-meta">Reviewers · {d().reviewers?.map(r=>r.login).join(", ") || "None"}</div>
                    <div class="review-meta">Labels · {it().labels?.join(", ") || "None"}</div>
                    <Show when={d().body} fallback={<p class="muted">No description provided.</p>}>
                      {(body) => <Markdown text={body()} />}
                    </Show>
                  </section>
                </Show>
                <Show when={current() === "timeline" || current() === "summary"}>
                  <For
                    each={comments()}
                    fallback={
                      <Show when={current() === "timeline"}>
                        <p class="hint">No comments or reviews yet.</p>
                      </Show>
                    }
                  >
                    {(c) => (
                      <section class="review-note">
                        <div class="review-meta">
                          <strong>{c.author}</strong>
                          {c.state?.toLowerCase().replaceAll("_", " ")} {c.at && new Date(c.at).toLocaleString()}
                          <Show when={c.path}>
                            {(path) => (
                              <button
                                class="btn plain"
                                disabled={!local() || busy()}
                                onClick={() => void workspace(path(), c.line ?? undefined)}
                              >
                                {path()}
                                {c.line ? ":" + c.line : ""}
                              </button>
                            )}
                          </Show>
                        </div>
                        <Show when={c.body}>{(body) => <Markdown text={body()} />}</Show>
                      </section>
                    )}
                  </For>
                </Show>
                <Show when={current() === "commits"}>
                  <For each={d().commits} fallback={<p class="hint">No commits available.</p>}>
                    {(c) => (
                      <section class="review-note">
                        <div class="review-meta">
                          <code title={c.sha}>{c.sha.slice(0, 8)}</code>
                          <strong>{c.author}</strong>
                          {c.at && new Date(c.at).toLocaleString()}
                        </div>
                        <div class="commit-message">{c.message}</div>
                      </section>
                    )}
                  </For>
                </Show>
              </>
            )}
          </Show>
        </div>
      </Show>
      <Show when={code() && !issue()}>
        <div class="review-code" classList={{ hidden: current() !== "code" }}>
          <Show when={page()}>
            <div class="review-meta">
              <button class="btn" disabled={diff.loading || page()===1} onClick={()=>setPage(page()-1)}>Previous</button>
              File page {page()} · GitHub shows up to 3,000 files. Some patches may be omitted.
              <button class="btn" disabled={diff.loading || !!diff.error || page()===60 || (diff()?.match(/^diff --git /gm)?.length ?? 0)<50} onClick={()=>setPage(page()+1)}>Next</button>
            </div>
          </Show>
          <Show
            when={!diff.error}
            fallback={
              <div class="notice bad">
                {String(diff.error)}{" "}
                <button class="btn" onClick={() => void retry()}>
                  Retry
                </button>
              </div>
            }
          >
            <Show
              when={!diff.loading && diff() !== undefined}
              fallback={<p class="hint pad">Loading changed files…</p>}
            >
              <ReviewDiff
                summary={() => showTab("summary")}
                reviewers={data() ? manageReviewers : undefined}
                comments={data()?.comments}
                diff={diff()!}
                revision={itemKey(it()) + ":" + (data()?.head ?? it().updatedAt)}
                open={local() ? workspace : undefined}
              />
            </Show>
          </Show>
        </div>
      </Show>
    </article>
  );
}

export function ForgeView() {
  onMount(() => void refresh());
  const repos = () => st.forge?.repos ?? [];
  const scoped = () => repos().find((r) => key(r) === scope());
  const [order,setOrder] = createSignal("updated");
  const items = createMemo(() => {
    const text = query().trim().toLowerCase();
    return (st.forge?.items ?? [])
      .filter(
        (i) =>
          (!scoped() || scope() === i.forge + ":" + i.repo) &&
          (filter() === "all" ||
            filter() === i.kind ||
            (filter() === "needs" &&
              (i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes"))))) &&
          (i.repo + " #" + i.number + " " + i.title + " " + i.author + " " + i.branch + " " + (i.labels??[]).join(" ")).toLowerCase().includes(text),
      )
      .sort((a,b) => order()==="old" ? a.updatedAt-b.updatedAt : order()==="size" ?
          (b.additions??0)+(b.deletions??0)-(a.additions??0)-(a.deletions??0) : b.updatedAt-a.updatedAt);
  });
  const item = () => items().find((i) => itemKey(i) === selected()) ?? items()[0];
  const repo = () => repos().find((r) => r.forge === item()?.forge && r.name === item()?.repo);
  return (
    <div class="page review-page">
      <div class="page-head">
        <PageTitle icon="forge">Code review</PageTitle>
        <For each={st.forge?.accounts}>
          {(a) => (
            <span class="account" title={a.error ?? a.host}>
              <span class={"dot " + (a.error ? "dot-bad" : "dot-ok")} />
              {a.user ?? a.id}
            </span>
          )}
        </For>
        <span class="grow" />
        <span class="muted small">
          {st.forge?.loading ? "Refreshing…" : st.forge?.fetchedAt ? "Updated " + ago(st.forge.fetchedAt) : ""}
        </span>
        <button
          class="icon-btn"
          disabled={st.forge?.loading}
          onClick={() => void refresh(true)}
          title="Refresh"
          aria-label="Refresh"
        >
          <Icon name="refresh" size={15} />
        </button>
      </div>
      <For each={st.forge?.accounts.filter((a) => a.error)}>
        {(a) => (
          <div class="notice bad">
            {a.id} · {a.error}
          </div>
        )}
      </For>
      <div class="review-split">
        <aside class="review-inbox">
          <input
            type="search"
            aria-label="Search forge"
            placeholder="Search title, #number, author or label"
            value={query()}
            onInput={(e) => setQuery(e.currentTarget.value)}
          />
          <select aria-label="Repository" value={scope()} onChange={(e) => setScope(e.currentTarget.value)}>
            <option value="">All repositories</option>
            <For each={repos()}>
              {(r) => (
                <option value={key(r)} selected={key(r) === scope()}>
                  {r.name} · {r.forge}
                </option>
              )}
            </For>
          </select>
          <select aria-label="Sort reviews" onChange={e=>setOrder(e.currentTarget.value)}>
            <option value="updated">Sort · Recently updated</option><option value="old">Oldest update</option><option value="size">Largest diff</option>
          </select>
          <Segmented
            label="Filter"
            value={filter()}
            onChange={setFilter}
            options={[
              { id: "all", label: "All" },
              { id: "needs", label: "Needs me" },
              { id: "pr", label: "Mine" },
              { id: "issue", label: "Issues" },
            ]}
          />
          <div class="review-list">
            <For each={COLUMNS}>
              {(c) => {
                const rows = () => items().filter((i) => i.kind === c.kind);
                return (
                  <Show when={rows().length}>
                    <h3>
                      {c.title}
                      <span>{rows().length}</span>
                    </h3>
                    <For each={rows()}>
                      {(i) => (
                        <Row
                          it={i}
                          on={item() === i}
                          pick={() => {
                            if (item() !== i) setTab("summary");
                            select(itemKey(i));
                          }}
                        />
                      )}
                    </For>
                  </Show>
                );
              }}
            </For>
            <Show when={!items().length}>
              <p class="hint pad">{st.forge?.loading ? "Loading…" : "No matching reviews or issues."}</p>
            </Show>
          </div>
        </aside>
        <Show
          keyed
          when={item() && repo() && itemKey(item())}
          fallback={
            <div class="editor-empty">
              <Icon name="forge" size={30} />
              <strong>{scoped()?.name ?? "No review selected"}</strong>
              <Show when={scoped() && !scoped()?.projectId}>
                <button class="btn" disabled={cloning()} onClick={() => void clone(scoped()!)}>
                  Clone repository
                </button>
              </Show>
            </div>
          }
        >
          {(_key) => <Detail it={item()!} repo={repo()!} />}
        </Show>
      </div>
    </div>
  );
}
