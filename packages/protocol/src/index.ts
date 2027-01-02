export const PROTOCOL_VERSION = 1;
export const DEFAULT_PORT = 7317;
export const MARK_OPEN = "\u0001";
export const MARK_CLOSE = "\u0002";

export type SessionKind = "shell" | "agent" | "editor" | "command";
export type SessionStatus = "running" | "idle" | "exited";
/** How a session is shown: the agent's own CLI in a terminal, or a chat driven over the agent's structured protocol. */
export type SessionView = "terminal" | "chat";
/** Agents Saturn can drive as a chat. */
export type ChatDriver = "claude" | "codex" | "pi" | "acp";
export type Effort = "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent";
/** "ask" asks before commands and edits outside the workspace sandbox; "auto" lets the agent's own reviewer decide what is safe; "full" never asks. */
export type Access = "readonly" | "ask" | "auto" | "full";
export const DEFAULT_ACCESS: Access = "auto";

export interface Project {
  id: string;
  name: string;
  repos: Repo[];
  wiki: string | null;
  createdAt: number;
  /** Commands and tests hidden from the inspector, as `kind:name`. */
  hidden: string[];
}

export interface Repo {
  name: string;
  path: string;
  /** The origin URL, so the same repo on two machines can show as one project. */
  remote?: string;
}

export interface Session {
  id: string;
  projectId: string;
  repo: string;
  branch: string | null;
  cwd: string;
  kind: SessionKind;
  agent: string | null;
  model: string | null;
  /** Session override. "default" explicitly restores the agent's default. */
  effort?: Effort | "default" | null;
  /** What the agent says it runs, with its effort, e.g. "Opus 5.5 · medium effort"; null until a chat agent reports it. */
  modelLabel: string | null;
  command: string[];
  title: string;
  titleLocked: boolean;
  status: SessionStatus;
  exitCode: number | null;
  archived: boolean;
  createdAt: number;
  lastActivity: number;
  prompt: string | null;
  settledAt: number | null;
  summaryPath: string | null;
  view: SessionView;
  driver: ChatDriver | null;
  /** The agent's own session or thread id, used to resume it in either view. */
  ref: string | null;
  /** Threads other agents have had on this session, by agent name; the active one is in `ref`. */
  refs: Record<string, string>;
  access: Access;
  /** Set when another session's agent started this one as a task; it is shown as a card in that chat instead of a tab. */
  parentId: string | null;
}

export type ChatItem =
  /** images are ids in saturnd's image store; fetch them with images.get. */
  | { kind: "user"; id: string; text: string; images?: string[] }
  | { kind: "assistant"; id: string; text: string }
  | { kind: "reasoning"; id: string; text: string }
  | { kind: "tool"; id: string; name: string; summary: string; detail: string; output: string | null; status: "running" | "done" | "error"; images?: string[]; startedAt?: number; endedAt?: number }
  | { kind: "notice"; id: string; text: string; tone: "info" | "error" };

export interface ChatApproval {
  id: string;
  title: string;
  detail: string;
  /** Set when the agent asks the user something instead of asking leave to act; answered with chat.answer. */
  questions?: ChatQuestion[];
}

export interface ChatQuestion {
  id: string;
  header: string;
  question: string;
  options: { label: string; description: string }[];
  /** Several options may be picked. */
  multi: boolean;
  /** A free-text answer is allowed besides the options; always so when there are none. */
  other: boolean;
  /** The answer is a password, token or key: masked while typed and kept out of the chat. */
  secret: boolean;
}

/** Answers by question id; a question nobody answered is left out. */
export type ChatAnswers = Record<string, string[]>;

export type ApprovalDecision = "allow" | "always" | "deny";

export interface ChatState {
  suggestions?: boolean;
  suggestion?: string | null;
  sessionId: string;
  items: ChatItem[];
  busy: boolean;
  /** Commands and agents still running after the turn that started them; an older saturnd leaves it out. */
  background?: number;
  approvals: ChatApproval[];
  /** False while the history is still being loaded from the agent. */
  ready: boolean;
}

/** The delegate tool answers with this phrase; the chat finds the task's card by it, also in history loaded from the agent. */
export const TASK_STARTED = /Started task ([\w-]+)/;

/** A call to Saturn's delegate tool: `mcp__saturn__delegate` in Claude, `saturn.delegate` in Codex, `mcp_saturn_delegate` in Antigravity. */
export function isDelegate(item: ChatItem): item is Extract<ChatItem, { kind: "tool" }> {
  return item.kind === "tool" && /^(mcp__saturn__|saturn\.|mcp_saturn_)delegate$/.test(item.name);
}

/** The task a chat item started, when its output says so. */
export function delegatedTask(item: ChatItem): string | null {
  return isDelegate(item) ? (TASK_STARTED.exec(item.output ?? "")?.[1] ?? null) : null;
}

/**
 * Which task each delegate call in a chat started. Some agents do not pass MCP output on, so a call that names no task
 * is matched to the chat's other tasks in the order they were started.
 */
export function delegations(items: ChatItem[], tasks: string[]): Map<string, string> {
  const calls = items.filter(isDelegate);
  const out = new Map<string, string>();
  for (const c of calls) {
    const id = delegatedTask(c);
    if (id) out.set(c.id, id);
  }
  const named = new Set(out.values());
  const rest = tasks.filter((t) => !named.has(t));
  for (const c of calls) if (!out.has(c.id) && c.status !== "error" && rest.length) out.set(c.id, rest.shift()!);
  return out;
}

export type WorkItem = Extract<ChatItem, { kind: "tool" | "reasoning" }>;
export type ChatRow = { key: string; item: ChatItem } | { key: string; work: WorkItem[] };

export interface ChatRowOptions {
  tools: "collapsed" | "expanded" | "hidden";
  reasoning: "collapsed" | "expanded" | "hidden";
  /** Items shown as a task's card. */
  tasks: ReadonlyMap<string, string>;
  /** The item the agent is on now; null when it is idle. */
  live: string | null;
}

/**
 * A chat as it is shown: the tool calls and thinking between two messages become one row of work. Thinking the user
 * wants open stays a row of its own, and with tool calls hidden the few left in view are not batched.
 */
export function chatRows(items: ChatItem[], o: ChatRowOptions): ChatRow[] {
  const out: ChatRow[] = [];
  let run: WorkItem[] = [];
  const flush = () => {
    const tool = run.find((it) => it.kind === "tool");
    if (tool) out.push({ key: `work:${tool.id}`, work: run });
    else for (const item of run) out.push({ key: item.id, item });
    run = [];
  };
  for (const it of items) {
    const task = o.tasks.has(it.id);
    if (it.kind === "tool" && o.tools === "hidden" && it.status === "done" && !task) continue;
    if (it.kind === "reasoning" && it.id !== o.live && (o.reasoning === "hidden" || !it.text)) continue;
    const batched = o.tools !== "hidden" && !task && (it.kind === "tool" || (it.kind === "reasoning" && o.reasoning !== "expanded"));
    if (batched) run.push(it as WorkItem);
    else {
      flush();
      out.push({ key: it.id, item: it });
    }
  }
  flush();
  return out;
}

export interface WorkSummary {
  steps: number;
  failed: number;
  /** From the first call's start to the last one's end; null when the agent's history has no times. */
  ms: number | null;
}

export function workSummary(work: WorkItem[]): WorkSummary {
  const calls = work.filter((it) => it.kind === "tool");
  const starts = calls.flatMap((c) => c.startedAt ?? []);
  const ends = calls.flatMap((c) => c.endedAt ?? []);
  return {
    steps: calls.length,
    failed: calls.filter((c) => c.status === "error").length,
    ms: starts.length && ends.length ? Math.max(0, Math.max(...ends) - Math.min(...starts)) : null,
  };
}

export type TaskStatus = "running" | "waiting" | "done" | "failed" | "stopped";

/** A session delegated by an agent, as that agent sees it. */
export interface Task {
  id: string;
  agent: string;
  model: string | null;
  title: string;
  status: TaskStatus;
  /** The agent's last answer, or what went wrong. */
  result: string | null;
  /** What the task waits for the user to approve. */
  waitingFor: string[];
}

export interface SessionHit {
  session: Session;
  snippet: string | null;
}

export interface ImportedThread {
  id: string;
  title: string;
  project: string;
  agent: string;
  settled: boolean;
  /** The agent still has the conversation. Without it the text is kept, and handed to the agent with the next message. */
  resumes: boolean;
}

export interface ImportResult {
  dryRun: boolean;
  source: string;
  projects: Project[];
  threads: ImportedThread[];
  /** Threads an earlier import already brought over; they are left as they are. */
  existing: number;
}

export interface SettleResult {
  session: Session;
  path: string;
  summarizer: string | null;
}

export type ConfigSource =
  | "saturn.toml"
  | "saturn.local.toml"
  | "package.json"
  | "justfile"
  | "Makefile"
  | "composer.json"
  | "deno.json"
  | "Cargo.toml"
  | "pyproject.toml"
  | "phpunit.xml"
  | "go.mod";

export interface CommandDef {
  name: string;
  run: string;
  dir: string | null;
  source: ConfigSource;
}

/** Extra args and env that make a runner write JUnit XML; "{report}" is replaced with the file Saturn reads afterwards. */
export interface Reporter {
  args: string[];
  env: Record<string, string>;
}

export interface TestDef {
  name: string;
  run: string;
  dir: string | null;
  source: ConfigSource;
  report: string | null;
  reporter: Reporter | null;
}

export interface AgentDef {
  efforts?: Record<string, Effort[]>;
  name: string;
  run: string;
  models: string[];
  installed?: boolean;
  /** Set when Saturn can also run this agent as a chat. */
  chat?: ChatDriver;
  /** For chat = "acp": the command that starts its Agent Client Protocol server, with {model}. */
  acp?: string;
  /** For chat = "acp": the command that opens one of its conversations in its CLI, with {ref} and {model}. */
  resume?: string;
  /** For Codex: the CODEX_HOME it runs with, which gives it its own login. */
  home?: string;
}

export interface RepoConfig {
  path: string;
  hasConfig: boolean;
  setup: string[];
  commands: CommandDef[];
  tests: TestDef[];
  services: { compose: string | null; ports: Record<string, number> };
  errors: string[];
}

export type TestStatus = "running" | "passed" | "failed" | "error";

export interface TestFailure {
  name: string;
  file: string | null;
  line: number | null;
  col: number | null;
  message: string;
}

export interface TestRun {
  id: string;
  sessionId: string;
  name: string;
  command: string;
  cwd: string;
  status: TestStatus;
  startedAt: number;
  endedAt: number | null;
  passed: number;
  failed: number;
  skipped: number;
  failures: TestFailure[];
  output: string;
}

export interface UsageWindow {
  label: string;
  used: number;
  resetsAt: number | null;
}

export type ResetOutcome = "reset" | "nothingToReset" | "noCredit" | "alreadyRedeemed";
export interface PlanUsage {
  resetCredits?: { count: number; expiresAt: number | null };
  accountKey?: string;
  provider: string;
  label: string;
  source: string;
  windows: UsageWindow[];
  error: string | null;
  fetchedAt: number;
}

export interface MachineStats {
  pressure?: {
    memory:boolean;
    cpu:boolean;
    io:boolean;
    disk:boolean;
    threads:{sessionId:string;rss:number;cpu:number}[];
  };
  name: string;
  platform: string;
  cpu: number;
  memUsed: number;
  memTotal: number;
  load: [number, number, number];
  agents: number;
  sessions: number;
  uptime: number;
  /** Missing from daemons older than the GPU readings. */
  gpus?: Gpu[];
  /** Watts the machine draws, from the power supply or a discharging battery. */
  power?: number | null;
}

export interface Gpu {
  name: string;
  util: number;
  memUsed: number;
  memTotal: number;
  power: number | null;
}

/** A machine reading, averaged over a bucket of history. */
export interface Sample {
  at: number;
  cpu: number;
  memUsed: number;
  memTotal: number;
  gpu: number | null;
  gpuMem: number | null;
  gpuMemTotal: number | null;
  power: number | null;
  gpuPower: number | null;
}

/** Tokens per agent, model and hour; cost is in US dollars and null when the agent does not price it. */
export interface Spend {
  sessionId?: string;
  unpriced?: number;
  agent: string;
  model: string;
  hour: number;
  turns: number;
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  cost: number | null;
}

export interface Usage {
  plans: PlanUsage[];
  machine: MachineStats;
}

/** A worktree saturnd made, with what decides whether the cleanup may remove it. */
export interface WorktreeInfo {
  projectId: string;
  repo: string;
  path: string;
  branch: string | null;
  /** Sessions in it that are not archived; the cleanup leaves it while there are any. */
  sessions: number;
  dirty: boolean;
  /** Every commit on the branch is already on the default branch. */
  merged: boolean;
  lastActivity: number;
}

export interface Worktrees {
  cleanup: boolean;
  idleDays: number;
  list: WorktreeInfo[];
}

export interface WikiStatus {
  commits?:number | null;
  path: string | null;
  exists: boolean;
  isGit: boolean;
  remote: string | null;
  projectId: string | null;
  sync: { at: string | null; lastRun: number | null; lastResult: string | null };
  maintainer: { model: string | null; prAuto: boolean; run: string | null; at: string | null; lastRun: number | null; lastSession: string | null };
}

/** Another saturnd from [machines.<name>], with its token read from `token` or `token_file`. */
export interface MachineInfo {
  name: string;
  url: string;
  token: string | null;
  icon: string | null;
  error: string | null;
}

export type SyncPart = "app" | "keys" | "plugins";

/** One machine's settings, as sync.export gives them and sync.import takes them. */
export interface SyncBundle {
  machine: string;
  app: Record<string, unknown> | null;
  keys: string | null;
  plugins: { config: Record<string, unknown>; files: { path: string; text: string }[] } | null;
}

/** What an import changed; all false when the other machine already had the same. */
/** An Android emulator definition (AVD) on the daemon's machine. */
export interface Avd {
  name: string;
  title: string;
  api: string | null;
  device: string | null;
  width: number;
  height: number;
}

/** An emulator that is running, whoever started it: Saturn, an agent or Android Studio. */
export interface Emulator {
  serial: string;
  avd: string;
  title: string;
  /** Its screen in its natural orientation, in pixels. */
  width: number;
  height: number;
  /** False when it was started without gRPC, so its screen can't be shown. */
  viewable: boolean;
  booted: boolean;
}

export interface DeviceList {
  avds: Avd[];
  running: Emulator[];
  /** The SDK Saturn found, if any. */
  sdk: string | null;
  /** Why there is nothing to start. */
  problem: string | null;
}

/** A picture of the screen as it is turned; rotation is 0 upright, 1 and 3 on their sides, 2 upside down. */
export interface DeviceFrame {
  seq: number;
  width: number;
  height: number;
  rotation: number;
  /** A JPEG, base64. */
  data: string;
}

export interface DeviceApps {
  /** Packages installed on the emulator that didn't come with it. */
  installed: string[];
  /** Android apps in the session's checkout. */
  project: { name: string; package: string; dir: string }[];
  /** APKs the checkout has built, newest first. */
  apks: { path: string; name: string; size: number; at: number }[];
}

/** A screenshot or recording in a session's tmp folder on the session's machine. It goes when the session is settled. */
export interface Snapshot {
  name: string;
  path: string;
  size: number;
  at: number;
  kind: "image" | "video";
}

export interface SyncResult {
  app: boolean;
  keys: boolean;
  plugins: boolean;
  files: number;
}

/** [app] in config.toml: the desktop app's settings. The daemon stores them as they come; the app owns names and defaults. */
export type AppConfig = Record<string, unknown>;

export type PluginKind = "theme" | "plugin";

/** A folder in ~/.config/saturn/plugins (or one shipped with Saturn) with a plugin.toml, a style.css and/or a main.js. */
export interface PluginInfo {
  id: string;
  name: string;
  description: string;
  version: string;
  kind: PluginKind;
  css: boolean;
  js: boolean;
  builtin: boolean;
  /** On for a plugin listed in [plugins] enabled, or the theme picked in [plugins] theme. */
  active: boolean;
  error: string | null;
}

export interface PluginCode {
  id: string;
  css: string | null;
  js: string | null;
}

export interface PluginState {
  dir: string;
  theme: string | null;
  plugins: PluginInfo[];
  /** The code the app runs: the theme first, then each active plugin in [plugins] enabled order. */
  code: PluginCode[];
}

export interface WikiPage {
  path: string;
  updatedAt: number;
}

export interface WikiFile {
  path: string;
  text: string;
  /** 0 when the page does not exist yet. */
  updatedAt: number;
}

export interface Skill {
  name: string;
  description: string;
  path: string;
}

/** AGENTS.md and the skills in the wiki, which Saturn hands every agent it starts. */
export interface Guide {
  agents: string | null;
  skills: Skill[];
}

export type CiState = "success" | "failure" | "pending" | null;
export type ReviewState = "approved" | "changes" | "required" | null;
export type ForgeKind = "github" | "forgejo";

export interface GitHubContributionDay {
  date: string;
  count: number;
  level: 0 | 1 | 2 | 3 | 4;
}

export interface GitHubContributions {
  login: string;
  total: number;
  fetchedAt: string;
  days: GitHubContributionDay[];
}

export type VoiceModelRole = "recommended" | "accurate" | "faster";

export interface VoiceModelInfo {
  id: string;
  name: string;
  filename: string;
  description: string;
  sizeBytes: number;
  languages: string[];
  accuracy: { en: number; da: number; multi: number };
  speed: number;
  role?: VoiceModelRole;
  downloaded: boolean;
  active: boolean;
  downloading?: boolean;
  progress?: number;
  error?: string;
}

export interface VoiceModelsState {
  active: string | null;
  envOverride: string | null;
  modelsDir: string;
  whisperInstalled: boolean;
  models: VoiceModelInfo[];
}

export interface ForgeAccount {
  id: string;
  kind: ForgeKind;
  host: string;
  user: string | null;
  error: string | null;
}

export interface ForgeItem {
  kind: "review" | "pr" | "issue";
  forge: string;
  repo: string;
  number: number;
  title: string;
  url: string;
  author: string | null;
  updatedAt: number;
  draft: boolean;
  branch: string | null;
  base: string | null;
  fork: boolean;
  additions: number | null;
  deletions: number | null;
  ci: CiState;
  review: ReviewState;
  labels: string[];
}

export interface ForgeRepo {
  forge: string;
  name: string;
  url: string;
  cloneUrl: string;
  ci: CiState;
  pushedAt: number;
  projectId: string | null;
  attention: number;
}

export interface ForgeState {
  accounts: ForgeAccount[];
  repos: ForgeRepo[];
  items: ForgeItem[];
  fetchedAt: number | null;
  loading: boolean;
}

export type ForgeRef = Pick<ForgeItem,"forge"|"repo"|"number">;
export interface ForgeReviewer { login: string; team: boolean; name: string | null }
export interface ForgeDetail {
  reviewers: ForgeReviewer[];
  head: string | null;
  body: string | null;
  comments: {author:string|null; body:string|null; state:string|null; path:string|null; line:number|null; at:string|null}[];
  commits: {sha:string; message:string; author:string|null; at:string|null}[];
  warnings:string[];
}

export interface ForgeOpened {
  session: Session;
  projectId: string;
  branch: string;
  diffFile: string | null;
  note: string | null;
}

/** Browse types from crates/saturn-forge/src/browse.rs. Inbox `ForgeDetail` stays the review payload. */
export type ForgeItemState = "open" | "closed" | "merged";

export interface ForgeListed extends ForgeItem {
  state: ForgeItemState;
}

export interface ForgeCheck {
  name: string;
  state: CiState;
}

export interface ForgeBrowseReviewer {
  login: string;
  state: "approved" | "changes" | "commented" | "requested";
}

export interface ForgeBrowseComment {
  author: string | null;
  body: string;
  createdAt: number;
}

export interface ForgeBrowseDetail {
  forge: string;
  repo: string;
  number: number;
  kind: "review" | "pr" | "issue";
  title: string;
  url: string;
  author: string | null;
  state: ForgeItemState;
  draft: boolean;
  body: string;
  createdAt: number;
  updatedAt: number;
  branch: string | null;
  base: string | null;
  fork: boolean;
  additions: number | null;
  deletions: number | null;
  changedFiles: number | null;
  labels: string[];
  assignees: string[];
  milestone: string | null;
  reviewers: ForgeBrowseReviewer[];
  checks: ForgeCheck[];
  comments: ForgeBrowseComment[];
}

export type ServiceState = "running" | "restarting" | "paused" | "exited" | "created" | "dead" | "missing";

export interface ServiceInfo {
  name: string;
  state: ServiceState;
  status: string;
  health: string | null;
  image: string | null;
  ports: string[];
  cpu: number | null;
  mem: number | null;
  errors: number;
}

export type ServiceAction = "up" | "down" | "stop" | "start" | "restart" | "build";

export interface ServicesState {
  sessionId: string;
  cwd: string;
  compose: string | null;
  project: string;
  slot: number;
  env: Record<string, string>;
  services: ServiceInfo[];
  busy: string | null;
  error: string | null;
}

export type CustomAction = "command" | "test" | "shell" | "prompt" | "view";

export interface CustomBinding {
  keys: string;
  label: string;
  action: CustomAction;
  value: string;
}

export interface KeyConfig {
  path: string;
  /** Overrides of built-in actions by id; "" unbinds one. */
  bindings: Record<string, string>;
  custom: CustomBinding[];
  error: string | null;
}

/** A `saturn://pair` link carries the token, so it is shown only when asked for. */
export interface PairLink {
  url: string;
  link: string;
  /** The link as a QR code, black on white so phones read it in either theme. */
  svg: string;
  /** The url only works on the machine itself, so a phone cannot connect. */
  localOnly: boolean;
}

export interface Hello {
  protocol: number;
  version: string;
  machine: string;
  home: string;
  editor: string;
  /** The commit of an installed build; absent when saturnd runs from a checkout or is older. */
  commit?: string;
}

/** An installed build of Saturn, from the app.json scripts/install.sh writes. */
export interface Build {
  commit: string;
  time: number | null;
  dirty: boolean;
  /** The channel or branch it was installed from. */
  channel: string | null;
}

export interface Change {
  commit: string;
  time: number;
  subject: string;
}

/** The last `saturn update --apply` or rollback on a machine. */
export interface UpdateJob {
  state: "running" | "installed" | "failed";
  channel: string | null;
  commit: string | null;
  rollback: boolean;
  started: number;
  finished: number | null;
  /** saturnd was restarted by the update; otherwise it still runs the build before it. */
  restarted: boolean;
  error: string | null;
}

/** How an agent CLI was installed: "self" updates itself, "nix" comes from the Nix config. */
export type InstallMethod = "self" | "npm" | "nix" | "other";

export interface AgentUpdate {
  name: string;
  path: string;
  current: string | null;
  latest: string | null;
  available: boolean;
  method: InstallMethod;
  /** The command an update runs. */
  command: string | null;
  updating: boolean;
  error: string | null;
}

export interface UpdateStatus {
  /** "stable", "nightly", "main", "pr:12" or "branch:name". */
  channel: string;
  repo: string;
  current: Build | null;
  latest: Build | null;
  available: boolean;
  /** What the latest build has that this one lacks, newest first. */
  changes: Change[];
  previous: Build | null;
  checked: number | null;
  checking: boolean;
  error: string | null;
  job: UpdateJob | null;
  log: string[];
  agents: AgentUpdate[];
}

/** An image as sent from the client: base64 without the data: prefix. */
export interface ImageUpload {
  mediaType: string;
  data: string;
}

/** Any file sent from the client, base64; the agent gets a path to it in the session's tmp folder. */
export interface FileUpload {
  name: string;
  data: string;
}

export interface Attachment {
  kind: "file" | "test" | "text";
  label: string;
  value: string;
}

/** A column on the project board. Only the user moves a task to done; an agent stops at review. Ci and mergeable follow the checks of the task's pull request. */
export type BoardStatus = "backlog" | "ready" | "doing" | "blocked" | "review" | "ci" | "mergeable" | "done";
export const BOARD_COLUMNS: BoardStatus[] = ["backlog", "ready", "doing", "blocked", "review", "ci", "mergeable", "done"];

/** A checklist line in a task's markdown. */
export interface Subtask {
  index: number;
  text: string;
  done: boolean;
  /** The agent it was sent to says it is finished; the user ticks it off. */
  review: boolean;
  sessionId: string | null;
  /** The quoted lines under it, such as the note an agent left with its review. */
  notes: string[];
}

/** A task on the board: one markdown file in the project's wiki folder, tasks/<id>.md. */
export interface TaskProperties {
  module?: string;
  labels?: string[];
  priority?: string;
  due?: string;
  workType?: string;
}
export interface BoardTask {
  module?: string | null;
  labels?: string[];
  priority?: string | null;
  due?: string | null;
  workType?: string | null;
  /** "<project>/<id>", which blocked_by lines use too. */
  ref: string;
  id: string;
  projectId: string;
  title: string;
  status: BoardStatus;
  /** Where it shows: blocked while a task it waits for is not done, ci or mergeable while its pull request is open, otherwise its status. */
  column: BoardStatus;
  blockedBy: string[];
  /** The tasks in blockedBy that are not done, or that Saturn cannot find. */
  waitingOn: string[];
  /** The markdown under the title, subtasks included. */
  body: string;
  subtasks: Subtask[];
  created: string | null;
  updatedAt: number;
  path: string;
  /** The open pull request for it: the one its "pr" line names, or one from the branch of a session sent a subtask. */
  pr: TaskPr | null;
}

export interface TaskPr {
  forge: string;
  repo: string;
  number: number;
  title: string;
  url: string;
  draft: boolean;
  ci: CiState;
  review: ReviewState;
}

/** A phone's UnifiedPush registration, one for each machine it paired with. */
export interface PushDevice {
  previews?: boolean;
  relay?: boolean;
  endpoint: string;
  /** The phone's P-256 key and auth secret (base64url) the message is encrypted for, so the push server sees none of it. */
  p256dh: string;
  auth: string;
  name: string;
  /** Approvals waiting on you; on unless false. */
  approvals?: boolean;
  /** Chats that finished a turn; on unless false. */
  done?: boolean;
}

/** The decrypted push message. "dismiss" takes the notification away when an approval was answered elsewhere. */
export interface PushNote {
  environment?: string;
  kind: "approval" | "done" | "dismiss" | "test";
  session: string;
  title: string;
  body: string;
}

export interface HubSettings {
  enabled: boolean;
  organization: string;
  members: string[];
  joined: string | null;
}

export interface HubComment {
  id: number;
  issue: number;
  author: string | null;
  created: number;
  body: string;
}
export interface HubIssue {
  priority?: "none" | "urgent" | "high" | "normal" | "low";
  parent?: number | null;
  id: number;
  version: number;
  title: string;
  body: string;
  stage: "backlog" | "ready" | "doing" | "review" | "done";
  assignee: string;
  labels: string[];
}

export interface HubActivity {
  version: number;
  author: string | null;
  created: number;
  summary: string;
}
export interface DocPage {
  id: number;
  version: number;
  parent: number | null;
  task: string | null;
  title: string;
  body: string;
}
export interface DocRevision {
  version: number;
  title: string;
  updated: number;
  author: string | null;
}
export type DocEntry = Omit<DocPage, "body"> & DocRevision;
export type DocRequest =
  | { action: "list"; query?: string }
  | { action: "read"; id: number; version?: number }
  | { action: "save"; page: DocPage }
  | { action: "remove"; id: number; version: number };
export interface DocLibrary {
  pages: DocEntry[];
  page: DocPage | null;
  history: DocRevision[];
}
export interface HubBoard {
  activity?: HubActivity[];
  revision: string;
  unchanged: boolean;
  organization: string;
  members: string[];
  issues: HubIssue[];
  comments: HubComment[];
}

export interface HistoryEntry {
  excluded?: boolean;
  id: string;
  title: string;
  at: number;
}
export interface HubEnvironment {
  name: string;
  online: boolean;
}

export type DesignComponentKind = "button" | "input" | "text";

export interface DesignComponent {
  id: string;
  kind: DesignComponentKind;
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Design {
  version: number;
  html: string;
  css: string;
  purposes: Record<string, string>;
  strokes: [number, number][][];
  components?: DesignComponent[];
}
export interface WorkerEntry {
  base?: string | null;
  previous?: WorkerTarget[];
  job: string;
  machine: string | null;
  session: string | null;
  created: number;
  prompt: string;
  state: "pending" | "paused" | "launching" | "launched" | "check";
}
export interface WorkerJob { job: string; machine: string; session: string }
export interface WorkerTarget { followups?:boolean; machine: string; projectId: string; agent: string; model: string; limit?: number; maxCpu?: number | null; minFreeMiB?: number }
export interface SkillEntry {
  path: string;
  name: string;
  description: string;
  group: "Repository" | "Team" | "Personal" | "Bundled" | "Wiki";
  enabled: boolean;
  fresh: boolean;
  override: boolean;
}
export interface SkillList { skills: SkillEntry[]; folders: string[] }
export interface SkillChange {
  projectId?: string;
  sessionId?: string;
  visit?: boolean;
  paths?: string[];
  enabled?: boolean | null;
  add?: string;
  remove?: string;
  pull?: boolean;
}

export interface BotProfile {
  persistent?: boolean;
  avatar?: number;
  weekdays?: number[];
  startHour?: number;
  endHour?: number;
  id?: string;
  name: string;
  /** Empty for an orchestrator, which works across every project. */
  projectId: string;
  agent: string;
  model: string;
  instructions: string;
  memory: string;
  wikiPage?: string | null;
  task: string;
  intervalHours: number;
  /** Its threads see and steer sessions on every machine this one connects to as a Hub. */
  orchestrator?: boolean;
}

export interface Bot extends BotProfile {
  id: string;
  nextRun: number | null;
  lastRun: number | null;
  lastError: string | null;
  threads: string[];
}

export const botSchedules = [
  { hours: 0, label: "Manual" }, { hours: 1, label: "Hourly" }, { hours: 6, label: "Every 6 hours" },
  { hours: 24, label: "Daily" }, { hours: 168, label: "Weekly" },
];

export const orchestratorName = "J.A.R.V.I.S";
/** `projectId` of the orchestrators' own threads. No such project is listed. */
export const orchestratorProject = "orchestrator";

/** Without a project only an orchestrator can be made. */
export function newBot(projectId: string, agent: string): BotProfile {
  const bot = { projectId, agent, model: "", instructions: "", memory: "", task: "", intervalHours: 0 };
  return projectId ? { ...bot, name: "" } : { ...bot, name: orchestratorName, orchestrator: true };
}

export interface GitSnapshot {
  token: string;
  tip: string;
  size: number;
  dirty: boolean;
  common: string | null;
  count: number;
  files: string[];
}

export interface TransferOps {
  have: [{project:string; repo:string; branch:string}, string[]];
  prepare: [{id:string; have:string[]}, GitSnapshot];
  begin: [Record<never,never>, string];
  read: [{token:string; offset:number}, {data:string; size:number}];
  append: [{token:string; offset:number; data:string}, boolean];
  import: [{token:string; project:string; repo:string; tip:string}, boolean];
  drop: [{token:string}, boolean];
}

export type ChangeSet = {
  files: {path:string; added:number|null; removed:number|null; newFile?:boolean; patch?:string; created?:boolean; deleted?:boolean}[];
  total:number;
  skipped?:number;
};
export type TurnRecord = { id:string; plan:boolean; ms:number; changes:ChangeSet|null };

export type ProviderKind = "antigravity" | "claude" | "codex" | "pi" | "other";

export interface ProviderLoginState {
  id: string;
  url: string | null;
  needsCode: boolean;
  output: string;
}

export interface ProviderAuthStatus {
  name: string;
  kind: ProviderKind;
  builtin: boolean;
  installed: boolean;
  isolated: boolean;
  home: string | null;
  signedIn: boolean;
  account: string | null;
  login: ProviderLoginState | null;
}

export interface Methods {
  "chat.savePlan": {params:{id:string;filename:string;text:string};result:string};
  "chat.restoreFile": {params:{id:string;message:string;path:string;redo:boolean};result:boolean};
  "chat.context": {params:{id:string};result:{used?:number|null;limit?:number|null}|null};
  "chat.compact": {params:{id:string};result:boolean};
  "chat.rewindFiles": {params:{id:string;messages:string[];redo?:boolean};result:number};
  "chat.turns": {params:{id:string};result:TurnRecord[]};
  "chat.plan": Methods["chat.send"];
  "compose.plan": Methods["compose.start"];
  "workspace.transfer": { params: {op:keyof TransferOps} & TransferOps[keyof TransferOps][0]; result: TransferOps[keyof TransferOps][1] };
  "skills.document": { params:{path:string;projectId?:string;revision?:string;text?:string};result:{text:string;revision:string;readOnly:boolean} };
  "skills.list": { params: SkillChange; result: SkillList };
  "bots.list": { params: {}; result: Bot[] };
  "bots.save": { params: BotProfile; result: Bot };
  "bots.run": { params: { id: string; task?: string }; result: Session };
  "bots.delete": { params: { id: string }; result: boolean };
  "workers.capacity": { params: Record<string, never>; result: {active:number; cpu:number|null; freeMiB:number|null} };
  "workers.queue": { params: { parent: string }; result: WorkerEntry[] };
  "workers.pending": { params: { parent: string }; result: Omit<WorkerEntry, "prompt">[] };
  "workers.enqueue": { params: { parent: string; prompt:string; machine?:string; sameCommit?:boolean }; result: {job:string;base?:string|null} };
  "workers.dismiss": { params: { parent: string; job:string }; result: boolean };
  "workers.cancel": { params: { parent: string; job:string }; result: boolean };
  "workers.resume": { params: { parent: string; job:string }; result: boolean };
  "workers.jobs": { params: { parent: string }; result: WorkerJob[] };
  "workers.list": {params:{parent:string};result:WorkerTarget[]};
  "workers.configure": {params:{parent:string;targets:WorkerTarget[]};result:boolean};
  "workers.start": {params:{parent:string;prompt:string;machine?:string;wait?:number;sameCommit?:boolean};result:{job:string;session:string;machine:string;branch:string;base?:string|null}};
  "workers.send": {params:{parent:string;job:string;prompt:string};result:boolean};
  "workers.result": {params:{parent:string;job:string;wait?:number};result:{machine:string;job:string;task:Task & {checkout?:{commit:string;dirty:boolean}}}};
  "design.propose": { params: { session: string; version: number } & Partial<Pick<Design, "html" | "css" | "purposes" | "components">>; result: number };
  "design.proposals": { params: { projectId?: string; session?: string }; result: { id: number; session: string; version: number }[] };
  "design.preview": { params: { projectId?: string; session?: string; proposal: number }; result: Design };
  "design.dismiss": { params: { projectId?: string; session?: string; proposal: number }; result: boolean };
  "design.history": { params: { projectId?: string; session?: string }; result: number[] };
  "design.read": { params: { projectId?: string; session?: string; version?: number; revision?: number }; result: Design | null };
  "design.save": { params: { projectId?: string; session?: string; version: number; proposal?: number } & Partial<Design>; result: Design };
  "hub.history.exclude": { params: {name: string; session: string; excluded: boolean}; result: boolean };
  "hub.history.list": { params: { name: string; includeExcluded?: boolean }; result: HistoryEntry[] };
  "hub.history.read": { params: { name: string; session: string }; result: { at: number; items: ChatItem[] } };
  "hub.historySaved": { params: { enabled?: boolean }; result: boolean };
  "hub.historySetting": { params: { enabled?: boolean }; result: boolean };
  "hub.environments": { params: Record<string, never>; result: HubEnvironment[] };
  "hub.pty": {
    params: {name:string; method:"pty.attach"|"pty.input"|"pty.resize"|"pty.detach"; params:{id:string;data?:string;cols?:number;rows?:number}};
    result: {scrollback:string} | null;
  };
  "hub.call": { params: { name: string; method: string; params: unknown }; result: unknown };
  "hub.settings": { params: Record<string, never>; result: HubSettings };
  "hub.configure": { params: { enabled: boolean; organization: string }; result: HubSettings };
  "hub.invite": { params: { name: string }; result: string };
  "hub.revoke": { params: { name: string }; result: HubSettings };
  "hub.join": { params: { url: string; token: string }; result: HubSettings };
  "hub.leave": { params: Record<string, never>; result: HubSettings };
  "board.docs": { params: { project: string; request: DocRequest }; result: DocLibrary };
  "hub.docs": { params: DocRequest; result: DocLibrary };
  "hub.issues": { params: { action: "list" } | {action:"poll"; revision:string} | { action: "save"; issue: HubIssue } | { action:"thread"; issue:number } | { action:"comment"; issue:number; body:string }; result: HubBoard };
  hello: { params: Record<string, never>; result: Hello };
  "projects.list": { params: Record<string, never>; result: Project[] };
  "projects.create": { params: { name: string; paths?: string[] }; result: Project };
  "projects.add": { params: { name?: string; paths: string[] }; result: Project };
  "projects.clone": { params: { url: string; dir?: string }; result: Project };
  "projects.update": { params: { id: string; name?: string; wiki?: string | null; paths?: string[]; hidden?: string[] }; result: Project };
  "projects.remove": { params: { id: string }; result: null };
  "projects.branches": {
    params: { id: string; repo?: string };
    /** `default` is the branch new worktrees start from; a saturnd from before it sends none. */
    result: { current: string | null; default?: string | null; branches: string[] };
  };
  "sessions.list": { params: { archived?: boolean }; result: Session[] };
  "sessions.shellHere": { params: { id: string }; result: Session };
  "sessions.create": {
    params: {
      projectId: string;
      repo?: string;
      branch?: string;
      kind: SessionKind;
      command?: string;
      title?: string;
    };
    result: Session;
  };
  "sessions.changes": { params: { id: string; path?: string }; result: string | { total: number; files: { path: string; added: number | null; removed: number | null; newFile?: boolean }[] } };
  "sessions.rename": { params: { id: string; title: string }; result: Session };
  "sessions.archive": { params: { id: string; archived: boolean }; result: Session };
  "sessions.kill": { params: { id: string }; result: null };
  "sessions.restart": { params: { id: string }; result: Session };
  "sessions.view": { params: { id: string; view: SessionView }; result: Session };
  "chat.suggestions": { params: { id: string; enabled: boolean }; result: boolean };
  "chat.limited": {params: Record<string, never>; result: string[]};
  "chat.resume": {params: {id:string; mode?: "off" | "once" | "night"}; result: {mode:"off" | "once" | "night"; retryAt:number|null}};
  "chat.get": { params: { id: string }; result: ChatState };
  /** The chats that are working or waiting on an approval; the rest are idle. */
  "chat.statuses": { params: Record<string, never>; result: Events["chat.status"][] };
  /** The VAPID public key a phone registers with its UnifiedPush distributor for this machine. */
  "push.resolve": { params: {id:string}; result: {environment:string|null;session:string}|null };
  "push.key": { params: Record<string, never>; result: { key: string } };
  "push.register": { params: PushDevice; result: null };
  "push.unregister": { params: { endpoint: string }; result: null };
  /** Sends a test notification to one registered phone and fails with the push server's answer. */
  "push.test": { params: { endpoint: string }; result: null };
  /** What the phone app scans to connect to this machine. */
  "pair.link": { params: Record<string, never>; result: PairLink };
  "chat.send": { params: { upload?: string; id: string; text: string; images?: ImageUpload[] }; result: null };
  "chat.switch": { params: { id: string; agent: string; model?: string }; result: Session };
  "chat.branch": { params: { id: string; message: string; before: boolean; fresh?: { expectedTarget: { createdAt: number; cwd: string; driver: ChatDriver | null; agent: string | null; model: string | null; effort: Effort | "default" | null; access: Access }; title: string } }; result: Session };
  "chat.access": { params: { id: string; access: Access }; result: Session };
  "chat.effort": { params: { id: string; effort: Effort | null }; result: Session };
  "images.get": { params: { id: string }; result: ImageUpload };
  /** An image file on the session's machine, as an agent links to it; a relative path starts in the session's folder. */
  "images.file": { params: { id: string; path: string }; result: ImageUpload };
  "chat.approve": { params: { id: string; approval: string; decision: ApprovalDecision }; result: null };
  /** Answers an approval's questions; the answers to `secret` question ids are masked in the chat from then on. */
  "chat.answer": { params: { id: string; approval: string; answers: ChatAnswers; secret?: string[] }; result: null };
  "chat.interrupt": { params: { id: string }; result: null };
  "tasks.start": { params: { parent: string; agent: string; prompt: string; model?: string; title?: string; branch?: string }; result: Task };
  /** With `wait`, answers once the task is no longer running, or after that many seconds. */
  "tasks.get": { params: { id: string; wait?: number }; result: Task };
  "tasks.list": { params: { parent: string }; result: Task[] };
  "tasks.send": { params: { id: string; text: string }; result: Task };
  "tasks.stop": { params: { id: string }; result: Task };
  "sessions.search": { params: { query: string; settledOnly?: boolean; projectId?: string; limit?: number }; result: SessionHit[] };
  "sessions.settle": { params: { id: string; notes?: string; dryRun?: boolean }; result: SettleResult };
  /** Brings T3 Code's threads over as sessions; `path` is its database, by default the one in ~/.t3. T3's data is only read. */
  "import.t3": { params: { path?: string; dryRun?: boolean }; result: ImportResult };
  "pty.attach": { params: { id: string; cols: number; rows: number }; result: { scrollback: string } };
  "pty.detach": { params: { id: string }; result: null };
  "pty.input": { params: { id: string; data: string }; result: null };
  "pty.resize": { params: { id: string; cols: number; rows: number }; result: null };
  "config.repo": { params: { projectId: string; repo?: string; branch?: string }; result: RepoConfig };
  "config.write": { params: { projectId: string; repo?: string; content: string }; result: RepoConfig };
  "config.suggest": { params: { projectId: string; repo?: string }; result: { path: string; content: string } };
  "agents.list": { params: Record<string, never>; result: AgentDef[] };
  "providers.list": { params: Record<string, never>; result: ProviderAuthStatus[] };
  "providers.login": { params: { name: string; isolated?: boolean }; result: ProviderAuthStatus };
  "providers.submitCode": { params: { name: string; code: string }; result: ProviderAuthStatus };
  "providers.cancelLogin": { params: { name: string }; result: ProviderAuthStatus };
  "providers.logout": { params: { name: string }; result: ProviderAuthStatus };
  "providers.add": { params: { base: "antigravity" | "claude" | "codex" | "pi"; name: string }; result: ProviderAuthStatus[] };
  "providers.remove": { params: { name: string }; result: ProviderAuthStatus[] };
  "compose.preview": {
    params: { agent: string; model: string; prompt: string; attachments?: Attachment[]; access?: Access; effort?: Effort };
    result: { argv: string[]; display: string };
  };
  "upload.begin": { params: { files: { name: string; size: number }[] }; result: string };
  "upload.chunk": { params: { upload: string; index: number; offset: number; data: string }; result: null };
  "upload.cancel": { params: { upload: string }; result: null };
  "compose.start": {
    params: {
      projectId: string;
      repo?: string;
      branch?: string;
      agent: string;
      model: string;
      effort?: Effort;
      prompt: string;
      attachments?: Attachment[];
      recordingDraft?: boolean;
      /** Only for the chat view; a CLI started in a terminal takes its prompt as text. */
      images?: ImageUpload[];
      files?: FileUpload[];
      upload?: string;
      view?: SessionView;
      access?: Access;
      /** A worktree of its own on a new branch named from the prompt, from `base` or the default branch. */
      worktree?: boolean;
      base?: string;
    };
    result: Session;
  };
  "composer.pulls": {
    params: ({ sessionId: string } | { projectId: string }) & { cursor?: string };
    result: { pulls: Pick<ForgeListed, "number" | "title" | "state" | "draft">[]; next: string | null };
  };
  "composer.paths": {params:({sessionId:string}|{projectId:string}) & {path:string};result:{name:string;directory:boolean}[]};
  "editor.search": { params: { sessionId: string; query: string }; result: {path:string;line:number;text:string}[] };
  "editor.list": { params: { sessionId: string; path: string }; result: {name: string; directory: boolean}[] };
  "editor.check": {params:{sessionId:string;path:string;text:string};result:{server:string;issues:{line:number;message:string}[]}};
  "editor.tools": {params:Record<string,never>;result:{name:string;path:string|null}[]};
  "editor.read": { params: { sessionId: string; path: string }; result: { text: string; revision: string } };
  "editor.save": { params: { sessionId: string; path: string; revision: string; text: string }; result: { revision: string } };
  "editor.open": { params: { sessionId: string; file: string; line?: number | null }; result: Session };
  "tests.run": { params: { sessionId: string; name: string }; result: TestRun };
  "tests.list": { params: { sessionId: string }; result: TestRun[] };
  "commands.run": { params: { sessionId: string; name: string }; result: Session };
  "usage.redeem": {
    params: { provider: string; accountKey: string; count: number };
    result: { outcome: ResetOutcome; refreshed: boolean };
  };
  "usage.get": { params: { refresh?: boolean }; result: Usage };
  /** check looks up the channel now; channel switches to another one first. */
  "android.latest": { params: Record<string, never>; result: {versionCode:number;sha256:string;size:number} | null };
  "android.read": { params: {sha256:string;offset:number}; result:string };
  "update.status": { params: { check?: boolean; channel?: string }; result: UpdateStatus };
  /** Installs the channel's build (saving it as the channel) and restarts saturnd. */
  "update.run": { params: { channel?: string }; result: UpdateStatus };
  "update.rollback": { params: Record<string, never>; result: UpdateStatus };
  "update.agent": { params: { name: string }; result: UpdateStatus };
  "usage.spend": { params: { since: number; bySession?: boolean }; result: Spend[] };
  "usage.history": { params: { since: number; points?: number }; result: Sample[] };
  "worktrees.list": { params: Record<string, never>; result: Worktrees };
  "worktrees.set": { params: { cleanup?: boolean; idleDays?: number }; result: Worktrees };
  "worktrees.clean": { params: Record<string, never>; result: { removed: string[] } };
  "wiki.status": { params: Record<string, never>; result: WikiStatus };
  "wiki.setup": {
    params: { path: string; remote?: string | null; syncAt?: string | null; prAuto?: boolean; maintainerModel?: string | null; maintainerRun?: string | null; maintainerAt?: string | null };
    result: WikiStatus;
  };
  "wiki.sync": { params: Record<string, never>; result: WikiStatus };
  "wiki.maintain": { params: Record<string, never>; result: Session };
  "machines.list": { params: Record<string, never>; result: MachineInfo[] };
  /** Saves the token to <config>/machines/<name>.token (mode 600) and adds [machines.<name>]. */
  "machines.add": { params: { name: string; url: string; token: string; icon?: string | null }; result: MachineInfo[] };
  "machines.remove": { params: { name: string }; result: MachineInfo[] };
  "sync.export": { params: { parts: SyncPart[] }; result: SyncBundle };
  /** Writes only what differs, and announces only that, so two machines syncing to each other settle at once. */
  "sync.import": { params: { bundle: SyncBundle }; result: SyncResult };
  "device.list": { params: Record<string, never>; result: DeviceList };
  /** Starts an AVD with no window of its own, or returns it when it already runs. */
  "device.start": { params: { avd: string }; result: Emulator };
  "device.stop": { params: { serial: string }; result: null };
  /** The next picture after `after`, sized to `width`; null when the screen didn't change for a while. */
  "device.frame": { params: { serial: string; width: number; after?: number }; result: DeviceFrame | null };
  /** A full-size PNG of the screen, base64. */
  "device.shot": { params: { serial: string }; result: { data: string; width: number; height: number } };
  /** x and y are 0..1 of the picture as it is shown. */
  "device.touch": { params: { serial: string; x: number; y: number; down: boolean; pointer?: number }; result: null };
  /** A key by its DOM name (GoBack, GoHome, AppSwitch, Enter, Backspace…), or text to type. */
  "device.key": { params: { serial: string; key?: string; text?: string }; result: null };
  "device.wheel": { params: { serial: string; x: number; y: number; dy: number }; result: null };
  /** Turns between portrait and landscape. */
  "device.rotate": { params: { serial: string }; result: null };
  "device.apps": { params: { serial: string; session?: string }; result: DeviceApps };
  "device.launch": { params: { serial: string; package: string }; result: null };
  /** Installs an APK on the daemon's machine, then opens `package` if given. */
  "device.install": { params: { serial: string; path: string; package?: string }; result: null };
  "app.get": { params: Record<string, never>; result: AppConfig };
  /** null removes a setting, so it falls back to the app's default. */
  "app.set": { params: { patch: Record<string, unknown> }; result: AppConfig };
  "snapshots.list": { params: { session: string }; result: Snapshot[] };
  /** data is base64; append adds to the end, so a long recording can go in pieces under the message size limit. */
  "snapshots.write": { params: { session: string; name: string; data: string; append?: boolean; offset?: number; eof?: boolean; marks?: number[] }; result: Snapshot };
  "snapshots.drawing": { params: { session: string; name: string; data: string; drawingIndex: number }; result: null };
  "voice.transcribe": { params: { data: string; m4a?: boolean; language?: "auto" | "da" | "en" }; result: string };
  "voice.models.list": { params: Record<string, never>; result: VoiceModelsState };
  "voice.models.download": { params: { id: string }; result: VoiceModelsState };
  "voice.models.select": { params: { id: string | null }; result: VoiceModelsState };
  "voice.models.remove": { params: { id: string }; result: VoiceModelsState };
  "github.contributions": { params: { refresh?: boolean }; result: GitHubContributions };
  "snapshots.send": { params: { session: string; name: string; microphone: boolean; cleanup?: boolean; marks?: number[]; language?: "auto" | "da" | "en" }; result: boolean | null };
  "snapshots.read": { params: { session: string; name: string }; result: ImageUpload };
  "snapshots.remove": { params: { session: string; name: string }; result: null };
  "plugins.get": { params: Record<string, never>; result: PluginState };
  /** Reads the plugin folders again and tells every window, for after you edit a plugin. */
  "plugins.reload": { params: Record<string, never>; result: PluginState };
  /** Turns a plugin on or off; for a theme, on picks it and off goes back to Saturn's own colours. */
  "plugins.set": { params: { id: string; active: boolean }; result: PluginState };
  "plugins.create": { params: { id: string; kind: PluginKind }; result: PluginState };
  "wiki.pages": { params: Record<string, never>; result: WikiPage[] };
  "wiki.read": { params: { path: string }; result: WikiFile };
  /** With updatedAt, a page changed on disk since it was read is refused instead of overwritten. */
  "wiki.write": { params: { path: string; text: string; updatedAt?: number | null }; result: WikiFile };
  "wiki.remove": { params: { path: string }; result: Record<string, never> };
  "wiki.guide": { params: Record<string, never>; result: Guide };
  "wiki.skill": { params: { name: string }; result: WikiFile };
  "services.get": { params: { sessionId: string }; result: ServicesState };
  "services.action": { params: { sessionId: string; action: ServiceAction; service?: string }; result: ServicesState };
  "services.logs": { params: { sessionId: string; service: string; since?: string | null; tail?: number }; result: { lines: string[] } };
  "services.shell": { params: { sessionId: string; service: string }; result: Session };
  "keys.get": { params: Record<string, never>; result: KeyConfig };
  "keys.set": { params: { bindings: Record<string, string>; custom: CustomBinding[]; expected?: KeyConfig }; result: KeyConfig };
  "forge.get": { params: { refresh?: boolean }; result: ForgeState };
  "forge.reviewerCandidates": { params: ForgeRef; result: {candidates: ForgeReviewer[]; warnings: string[]} };
  "forge.setReviewers": { params: ForgeRef & {reviewers: Pick<ForgeReviewer,"login"|"team">[]; requested: boolean}; result: null };
  "forge.detail": { params: ForgeRef; result: ForgeDetail };
  "forge.patch": { params: ForgeRef & {page?:number}; result: string };
  "forge.filePatch": {params:ForgeRef & {head:string;base:string;path:string};result:string};
  "forge.workspace": { params: ForgeRef; result: {base?:string;session:Session; head:string; diff:string; dirty:boolean} };
  "forge.open": { params: { forge: string; repo: string; number: number; mode: "shell" | "diff" | "review" }; result: ForgeOpened };
  "forge.approve": { params: { forge: string; repo: string; number: number }; result: null };
  "forge.clone": { params: { forge: string; repo: string; dir?: string }; result: Project };
  "forge.list": { params: { forge: string; repo: string; kind: "pr" | "issue"; state?: "open" | "closed" | "all" }; result: ForgeListed[] };
  "forge.view": { params: { forge: string; repo: string; number: number; kind: "pr" | "issue" }; result: ForgeBrowseDetail };
  "forge.merge": { params: { forge: string; repo: string; number: number; method?: "merge" | "squash" | "rebase" }; result: null };
  "forge.close": { params: { forge: string; repo: string; number: number; kind: "pr" | "issue"; reason?: string }; result: null };
  "forge.reopen": { params: { forge: string; repo: string; number: number; kind: "pr" | "issue" }; result: null };
  "forge.comment": { params: { forge: string; repo: string; number: number; kind: "pr" | "issue"; body: string }; result: null };
  "forge.issue_create": { params: { forge: string; repo: string; title: string; body?: string }; result: unknown };
  /** `project` is an id, a name or the slug in refs; left out, every project. */
  "board.list": { params: { project?: string; session?: string }; result: BoardTask[] };
  "board.get": { params: { ref?: string; session?: string }; result: BoardTask };
  "board.history": {params:{ref:string}; result:{at:number;changes:string[]}[]};
  "board.create": {
    params: TaskProperties & { project?: string; session?: string; title: string; body?: string; status?: BoardStatus; blockedBy?: string[]; subtasks?: string[] };
    result: BoardTask;
  };
  /** With `session` (an agent's MCP call) the task can reach review, not done. */
  "board.update": {
    params: TaskProperties & { ref?: string; session?: string; title?: string; status?: BoardStatus; body?: string; blockedBy?: string[]; addSubtasks?: string[]; pr?: string };
    result: BoardTask;
  };
  "board.subtask": { params: { ref: string; index: number; text?: string; done?: boolean; remove?: boolean }; result: BoardTask };
  "board.send": {
    params: { ref: string; index: number; agent: string; model?: string; repo?: string; branch?: string; access?: Access };
    result: { task: BoardTask; session: Session };
  };
  "board.review": { params: { session: string; note?: string }; result: BoardTask };
  "board.remove": { params: { ref: string }; result: null };
}

export type Method = keyof Methods;
export type Params<M extends Method> = Methods[M]["params"];
export type Result<M extends Method> = Methods[M]["result"];

export interface Events {
  "hub.environments": HubEnvironment[];
  "hub.connection": HubEnvironment;
  "hub.pty.data": {name:string; id:string; data:string};
  "hub.event": { name: string; event: string; data: unknown };
  "session.changed": Session;
  "session.removed": { id: string };
  "session.settled": { id: string; path: string; summarized: boolean; error: string | null };
  "project.changed": Project;
  "project.removed": { id: string };
  "pty.data": { id: string; data: string };
  "pty.exit": { id: string; code: number | null };
  "chat.suggestion": { sessionId: string; enabled: boolean; text: string | null };
  "chat.limited": {sessionId:string; limited:boolean};
  "chat.reset": ChatState;
  "chat.item": { sessionId: string; item: ChatItem };
  /** Appends streamed text to an item: the text of a message or reasoning, or the output of a tool. */
  "chat.delta": { sessionId: string; itemId: string; text: string };
  "chat.status": { sessionId: string; busy: boolean; background?: number; approvals: ChatApproval[] };
  "test.changed": TestRun;
  "usage.changed": Usage;
  "update.changed": UpdateStatus;
  "wiki.changed": WikiStatus;
  "wiki.pages": { path: string };
  "app.changed": AppConfig;
  /** An emulator started or stopped through Saturn. */
  "device.changed": Record<string, never>;
  "machines.changed": MachineInfo[];
  "snapshots.changed": { session: string };
  "plugins.changed": PluginState;
  "board.changed": { projectId: string; ref: string };
  "forge.changed": ForgeState;
  "services.changed": ServicesState;
  "keys.changed": KeyConfig;
  "agents.changed": AgentDef[];
  "providers.changed": { providers: ProviderAuthStatus[] };
}

export type EventName = keyof Events;

export interface RpcRequest {
  id: number;
  method: string;
  params?: unknown;
}

export interface RpcResponse {
  id: number;
  result?: unknown;
  error?: { message: string };
}

export interface RpcEvent {
  event: string;
  data: unknown;
}

export type ServerMessage = RpcResponse | RpcEvent;

export function isEvent(m: ServerMessage): m is RpcEvent {
  return "event" in m;
}
export * from "./logs.ts";
