import {
  closeSync,
  constants,
  existsSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  statSync,
  writeSync,
} from "node:fs";
import { join } from "node:path";
import type { PluginCode, PluginInfo, PluginKind, PluginState } from "@saturn/protocol";
import { readConfig, tableBody, tableString, writeConfig } from "./config.ts";
import type { SaturnPaths } from "./home.ts";

const MANIFEST = "plugin.toml";
const CSS = "style.css";
const JS = "main.js";
const MAX_FILE = 2 << 20;
const ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;

const NORD_MANIFEST = `name = "Nord"
description = "Cool arctic blues, dark and light."
version = "1.0.0"
kind = "theme"
`;

const NORD_CSS = `/* Colours from the Nord palette, nordtheme.com (MIT). */
:root {
  --win: #2e3440;
  --side: #3b4252;
  --content: #2e3440;
  --elev: #3b4252;
  --elev-2: #434c5e;
  --text: #eceff4;
  --sec: rgba(216, 222, 233, 0.7);
  --ter: rgba(216, 222, 233, 0.4);
  --sep: rgba(216, 222, 233, 0.1);
  --sep-2: rgba(216, 222, 233, 0.16);
  --fill: rgba(76, 86, 106, 0.55);
  --fill-2: rgba(76, 86, 106, 0.32);
  --hover: rgba(216, 222, 233, 0.06);
  --term: #2b303b;
  --btn: #4c566a;
  --green: #a3be8c;
  --red: #bf616a;
  --orange: #d08770;
  --yellow: #ebcb8b;
  --acc: #5e81ac;
  --term-foreground: #d8dee9;
  --term-cursor: #88c0d0;
  --term-black: #3b4252;
  --term-red: #bf616a;
  --term-green: #a3be8c;
  --term-yellow: #ebcb8b;
  --term-blue: #81a1c1;
  --term-magenta: #b48ead;
  --term-cyan: #88c0d0;
  --term-white: #e5e9f0;
  --term-bright-black: #4c566a;
  --term-bright-red: #d08770;
  --term-bright-green: #b1d196;
  --term-bright-yellow: #f0d399;
  --term-bright-blue: #8fbcbb;
  --term-bright-magenta: #c895bf;
  --term-bright-cyan: #93ccdc;
  --term-bright-white: #eceff4;
}
:root[data-theme="light"] {
  --win: #eceff4;
  --side: #e5e9f0;
  --content: #f4f6f9;
  --elev: #ffffff;
  --elev-2: #e5e9f0;
  --text: #2e3440;
  --sec: rgba(59, 66, 82, 0.68);
  --ter: rgba(59, 66, 82, 0.4);
  --sep: rgba(46, 52, 64, 0.1);
  --sep-2: rgba(46, 52, 64, 0.16);
  --fill: rgba(76, 86, 106, 0.14);
  --fill-2: rgba(76, 86, 106, 0.07);
  --hover: rgba(46, 52, 64, 0.04);
  --term: #f4f6f9;
  --btn: #ffffff;
  --green: #6e8f55;
  --red: #b0444f;
  --orange: #c26a4a;
  --yellow: #b08a2e;
  --acc: #5e81ac;
  --term-foreground: #2e3440;
  --term-cursor: #5e81ac;
  --term-black: #3b4252;
  --term-red: #b0444f;
  --term-green: #5d7f45;
  --term-yellow: #96741f;
  --term-blue: #4c6f9a;
  --term-magenta: #8f6488;
  --term-cyan: #3f8597;
  --term-white: #7b8394;
  --term-bright-black: #4c566a;
  --term-bright-red: #c0545e;
  --term-bright-green: #6e8f55;
  --term-bright-yellow: #b08a2e;
  --term-bright-blue: #5e81ac;
  --term-bright-magenta: #a07597;
  --term-bright-cyan: #4f95a7;
  --term-bright-white: #9aa1ae;
}
`;

const PAPER_MANIFEST = `name = "Paper"
description = "Warm paper and ink, with a serif for reading."
version = "1.0.0"
kind = "theme"
`;

const PAPER_CSS = `:root {
  --win: #1d1b18;
  --side: #25221e;
  --content: #1a1815;
  --elev: #2a2722;
  --elev-2: #36322c;
  --text: #ede6d8;
  --sec: rgba(237, 230, 216, 0.62);
  --ter: rgba(237, 230, 216, 0.36);
  --sep: rgba(237, 230, 216, 0.09);
  --sep-2: rgba(237, 230, 216, 0.15);
  --fill: rgba(140, 128, 110, 0.26);
  --fill-2: rgba(140, 128, 110, 0.14);
  --hover: rgba(237, 230, 216, 0.06);
  --term: #171512;
  --btn: #45403a;
  --green: #8fb573;
  --red: #e0705f;
  --orange: #e3a052;
  --yellow: #e6c770;
  --acc: #c8743a;
  --term-foreground: #ede6d8;
  --term-cursor: #c8743a;
}
:root[data-theme="light"] {
  --win: #f6f1e7;
  --side: #ede6d8;
  --content: #fbf8f1;
  --elev: #fffdf8;
  --elev-2: #efe8da;
  --text: #2b2620;
  --sec: rgba(60, 50, 38, 0.66);
  --ter: rgba(60, 50, 38, 0.38);
  --sep: rgba(60, 45, 20, 0.1);
  --sep-2: rgba(60, 45, 20, 0.17);
  --fill: rgba(140, 120, 90, 0.16);
  --fill-2: rgba(140, 120, 90, 0.08);
  --hover: rgba(60, 45, 20, 0.04);
  --term: #fbf8f1;
  --btn: #fffdf8;
  --green: #4f8a3a;
  --red: #c0412f;
  --orange: #b8661c;
  --yellow: #a88414;
  --acc: #b0581e;
  --term-foreground: #2b2620;
  --term-cursor: #b0581e;
}
.md,
.wiki-preview {
  font-family: "Iowan Old Style", "Charter", "Georgia", serif;
  font-size: 14.5px;
}
`;

const PLUGIN_JS = `// Saturn runs this module when the plugin is turned on, and again on "Reload plugins".
// Everything registered through \`saturn\` is undone when the plugin is turned off or reloaded.
// The API is described in docs/plugins.md.

export default function activate(saturn) {
  saturn.command({
    id: "hello",
    title: "Say hello",
    run: () => saturn.toast(\`Hello from \${saturn.id}\`),
  });
}
`;

const THEME_CSS = `/* The dark colours go on :root, the light ones on :root[data-theme="light"].
   Every token Saturn uses is in its styles.css; these are the ones that change the most. */
:root {
  --win: #1f1f21;
  --side: #28282b;
  --content: #1c1c1e;
  --text: #f5f5f7;
  --acc: #0a84ff;
  --term: #161618;
  --term-foreground: #f5f5f7;
}
:root[data-theme="light"] {
  --win: #fbfbfc;
  --side: #eeeef0;
  --content: #ffffff;
  --text: #1d1d1f;
  --acc: #007aff;
  --term: #fdfdfd;
  --term-foreground: #1d1d1f;
}
`;

type Builtin = { id: string; manifest: string; css: string };

const BUILTIN: Builtin[] = [
  { id: "nord", manifest: NORD_MANIFEST, css: NORD_CSS },
  { id: "paper", manifest: PAPER_MANIFEST, css: PAPER_CSS },
];

type Manifest = {
  name: string;
  description: string;
  version: string;
  kind: PluginKind;
};

type Source =
  | { kind: "dir"; path: string }
  | { kind: "builtin"; builtin: Builtin };

type PluginsConfig = {
  enabled: string[];
  theme: string | null;
};

export function pluginsDir(config: string): string {
  return join(config, "plugins");
}

export function validPluginId(id: string): boolean {
  return ID.test(id);
}

function tomlString(table: Record<string, string>, key: string): string {
  return (table[key] ?? "").trim();
}

function skipTomlSpace(text: string, index: number): number {
  while (index < text.length && (text[index] === " " || text[index] === "\t")) index += 1;
  return index;
}

function parseTomlBasicString(text: string, start: number): { value: string; end: number } {
  let index = start + 1;
  let value = "";
  while (index < text.length) {
    const ch = text[index]!;
    if (ch === '"') return { value, end: index + 1 };
    if (ch === "\\") {
      const next = text[index + 1];
      if (next === undefined) break;
      const escaped =
        next === "n"
          ? "\n"
          : next === "t"
            ? "\t"
            : next === "r"
              ? "\r"
              : next === '"' || next === "\\"
                ? next
                : null;
      if (escaped === null) throw new Error(`invalid plugin.toml escape \\${next}`);
      value += escaped;
      index += 2;
      continue;
    }
    if (ch === "\n") break;
    value += ch;
    index += 1;
  }
  throw new Error("unterminated plugin.toml string");
}

function parseTomlLiteralString(text: string, start: number): { value: string; end: number } {
  const end = text.indexOf("'", start + 1);
  if (end < 0 || text.slice(start + 1, end).includes("\n")) {
    throw new Error("unterminated plugin.toml string");
  }
  return { value: text.slice(start + 1, end), end: end + 1 };
}

function parseManifestTable(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const raw of text.split("\n")) {
    let index = skipTomlSpace(raw, 0);
    if (index >= raw.length || raw[index] === "#") continue;
    if (raw[index] === "[") break;
    const keyMatch = /^[A-Za-z0-9_]+/.exec(raw.slice(index));
    if (!keyMatch) throw new Error(`invalid plugin.toml line ${JSON.stringify(raw)}`);
    const key = keyMatch[0];
    index = skipTomlSpace(raw, index + key.length);
    if (raw[index] !== "=") throw new Error(`invalid plugin.toml line ${JSON.stringify(raw)}`);
    index = skipTomlSpace(raw, index + 1);
    if (raw[index] === '"' || raw[index] === "'") {
      const parsed =
        raw[index] === '"'
          ? parseTomlBasicString(raw, index)
          : parseTomlLiteralString(raw, index);
      index = skipTomlSpace(raw, parsed.end);
      if (index < raw.length && raw[index] !== "#") {
        throw new Error(`invalid plugin.toml line ${JSON.stringify(raw)}`);
      }
      out[key] = parsed.value;
      continue;
    }
    // Non-string values are ignored, matching toml::Value::as_str.
    const rest = raw.slice(index);
    if (!rest || rest.startsWith("#")) {
      throw new Error(`invalid plugin.toml line ${JSON.stringify(raw)}`);
    }
  }
  return out;
}

function manifest(id: string, text: string): Manifest {
  const table = parseManifestTable(text);
  const kindName = tomlString(table, "kind");
  let kind: PluginKind;
  if (kindName === "" || kindName === "plugin") kind = "plugin";
  else if (kindName === "theme") kind = "theme";
  else throw new Error(`kind is "theme" or "plugin", not ${JSON.stringify(kindName)}`);
  const name = tomlString(table, "name");
  return {
    name: name || id,
    description: tomlString(table, "description"),
    version: tomlString(table, "version"),
    kind,
  };
}

function isFile(path: string): boolean {
  try {
    return statSync(path).isFile();
  } catch {
    return false;
  }
}

function sourceManifest(source: Source): string {
  if (source.kind === "builtin") return source.builtin.manifest;
  return readFileSync(join(source.path, MANIFEST), "utf8");
}

function sourceHas(source: Source, name: string): boolean {
  if (source.kind === "builtin") return name === CSS;
  return isFile(join(source.path, name));
}

function sourceFile(source: Source, name: string): string | null {
  if (source.kind === "builtin") return name === CSS ? source.builtin.css : null;
  const path = join(source.path, name);
  let size: number;
  try {
    const meta = statSync(path);
    if (!meta.isFile()) return null;
    size = meta.size;
  } catch {
    return null;
  }
  if (size > MAX_FILE) throw new Error(`${name} is over 2 MB`);
  return readFileSync(path, "utf8");
}

function sources(dir: string): [string, Source][] {
  const out: [string, Source][] = BUILTIN.map((builtin) => [
    builtin.id,
    { kind: "builtin", builtin },
  ]);
  const own: [string, Source][] = [];
  if (existsSync(dir)) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (!isFile(join(path, MANIFEST))) continue;
      if (!validPluginId(entry.name)) continue;
      own.push([entry.name, { kind: "dir", path }]);
    }
  }
  const kept = out.filter(([id]) => !own.some(([ownId]) => ownId === id));
  kept.push(...own);
  kept.sort((a, b) => a[0].localeCompare(b[0]));
  return kept;
}

function parseEnabled(config: string): string[] {
  const body = tableBody(config, "plugins");
  const match = /^\s*enabled\s*=\s*\[([\s\S]*?)\]/m.exec(body);
  if (!match) return [];
  const ids: string[] = [];
  const re = /"((?:\\.|[^"\\])*)"/g;
  let item: RegExpExecArray | null;
  while ((item = re.exec(match[1] ?? ""))) {
    ids.push(item[1]!.replace(/\\"/g, '"'));
  }
  return ids;
}

export function pluginsConfig(paths: SaturnPaths): PluginsConfig {
  const config = readConfig(paths);
  const theme = tableString(config, "plugins", "theme");
  return {
    enabled: parseEnabled(config),
    theme: theme?.trim() ? theme : null,
  };
}

function formatEnabled(ids: string[]): string {
  return `[${ids.map((id) => JSON.stringify(id)).join(", ")}]`;
}

function upsertPlugins(
  config: string,
  patch: { theme?: string | null; enabled?: string[] },
): string {
  const header = "[plugins]";
  const block = /(?:^|\n)(\[plugins\][\s\S]*?)(?=\n\[|$)/;
  const existing = block.exec(config);
  let body = existing?.[1] ?? header;
  if (!body.startsWith("[")) body = `${header}${body}`;
  const setKey = (key: string, line: string | null) => {
    const keyRe = new RegExp(`^\\s*${key}\\s*=\\s*(?:\\[[\\s\\S]*?\\]|.*)$`, "m");
    if (line === null) {
      body = body.replace(keyRe, "").replace(/\n{3,}/g, "\n\n");
      return;
    }
    if (keyRe.test(body)) body = body.replace(keyRe, line);
    else body = `${body.replace(/\s*$/, "")}\n${line}\n`;
  };
  if (patch.theme !== undefined) {
    setKey("theme", patch.theme ? `theme = ${JSON.stringify(patch.theme)}` : null);
  }
  if (patch.enabled !== undefined) {
    setKey("enabled", `enabled = ${formatEnabled(patch.enabled)}`);
  }
  const next = body.trimEnd();
  if (existing) {
    return config.replace(block, (full) => (full.startsWith("\n") ? `\n${next}` : next));
  }
  const trimmed = config.replace(/\s*$/, "");
  return `${trimmed}${trimmed ? "\n\n" : ""}${next}\n`;
}

/** Every plugin Saturn can find, and the code of the active ones. */
export function pluginState(paths: SaturnPaths): PluginState {
  const dir = pluginsDir(paths.config);
  const cfg = pluginsConfig(paths);
  const plugins: PluginInfo[] = [];
  const code: { rank: number; item: PluginCode }[] = [];
  for (const [id, src] of sources(dir)) {
    let parsed: Manifest | null = null;
    let error: string | null = null;
    try {
      parsed = manifest(id, sourceManifest(src));
    } catch (cause) {
      error = `${MANIFEST}: ${cause instanceof Error ? cause.message : String(cause)}`;
    }
    const css = sourceHas(src, CSS);
    const js = sourceHas(src, JS);
    if (!error && !css && !js) error = `no ${CSS} or ${JS}`;
    const info = parsed ?? {
      name: id,
      description: "",
      version: "",
      kind: "plugin" as const,
    };
    const rank =
      info.kind === "theme"
        ? cfg.theme === id
          ? 0
          : undefined
        : (() => {
            const index = cfg.enabled.indexOf(id);
            return index >= 0 ? index + 1 : undefined;
          })();
    if (rank !== undefined && error === null) {
      try {
        code.push({
          rank,
          item: {
            id,
            css: sourceFile(src, CSS),
            js: sourceFile(src, JS),
          },
        });
      } catch (cause) {
        error = cause instanceof Error ? cause.message : String(cause);
      }
    }
    plugins.push({
      builtin: src.kind === "builtin",
      active: rank !== undefined,
      id,
      name: info.name,
      description: info.description,
      version: info.version,
      kind: info.kind,
      css,
      js,
      error,
    });
  }
  code.sort((a, b) => a.rank - b.rank);
  return {
    dir,
    theme: cfg.theme,
    plugins,
    code: code.map((entry) => entry.item),
  };
}

function openDirNoFollow(path: string, label: string): number {
  try {
    return openSync(
      path,
      constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW,
    );
  } catch (cause) {
    try {
      if (lstatSync(path).isSymbolicLink()) {
        throw new Error(`${label} is a symlink`);
      }
    } catch (inner) {
      if (inner instanceof Error && inner.message.endsWith("is a symlink")) throw inner;
    }
    throw cause;
  }
}

function mkdirExclusive(path: string, id: string): void {
  try {
    mkdirSync(path, { mode: 0o700 });
  } catch (cause) {
    if ((cause as NodeJS.ErrnoException).code === "EEXIST") {
      throw new Error(`${id} already exists. Choose a new package ID.`);
    }
    throw cause;
  }
}

function writeExclusive(path: string, data: string): void {
  const fd = openSync(
    path,
    constants.O_CREAT | constants.O_EXCL | constants.O_WRONLY | constants.O_NOFOLLOW,
    0o600,
  );
  try {
    writeSync(fd, data);
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

/** Makes a starting point in the plugins folder. */
export function createPlugin(paths: SaturnPaths, id: string, kind: PluginKind): string {
  if (!validPluginId(id)) {
    throw new Error("a plugin id is lowercase letters, digits, - and _");
  }
  const kindName = kind === "theme" ? "theme" : "plugin";
  const entry = kind === "theme" ? CSS : JS;
  const source = kind === "theme" ? THEME_CSS : PLUGIN_JS;
  const manifestText = `name = "${id}"\ndescription = ""\nversion = "0.1.0"\nkind = "${kindName}"\n`;
  mkdirSync(paths.config, { recursive: true });
  const configFd = openDirNoFollow(paths.config, "config");
  const root = pluginsDir(paths.config);
  try {
    try {
      mkdirSync(root, { mode: 0o700 });
    } catch (cause) {
      if ((cause as NodeJS.ErrnoException).code !== "EEXIST") throw cause;
    }
    const rootFd = openDirNoFollow(root, "plugins");
    try {
      const dir = join(root, id);
      mkdirExclusive(dir, id);
      const dirFd = openDirNoFollow(dir, id);
      try {
        writeExclusive(join(dir, entry), source);
        writeExclusive(join(dir, MANIFEST), manifestText);
        fsyncSync(dirFd);
      } finally {
        closeSync(dirFd);
      }
      fsyncSync(rootFd);
      return dir;
    } finally {
      closeSync(rootFd);
    }
  } finally {
    closeSync(configFd);
  }
}

export function setPlugin(
  paths: SaturnPaths,
  params: Record<string, unknown>,
): PluginState {
  const id = String(params.id ?? "");
  if (typeof params.active !== "boolean") throw new Error("plugins.set needs active");
  const active = params.active;
  const expectedKind =
    params.kind === "theme" || params.kind === "plugin" ? params.kind : undefined;
  const allowJs = typeof params.allowJs === "boolean" ? params.allowJs : undefined;
  const state = pluginState(paths);
  let kind: PluginKind;
  if (!active && expectedKind === "theme" && state.theme === id) {
    kind = "theme";
  } else {
    const plugin = state.plugins.find((item) => item.id === id);
    if (!plugin) throw new Error(`no plugin named ${JSON.stringify(id)}`);
    if (
      (expectedKind !== undefined && expectedKind !== plugin.kind) ||
      (active && plugin.js && allowJs === false)
    ) {
      throw new Error("Plugin changed. Refresh the list and review it again.");
    }
    kind = plugin.kind;
  }
  const cfg = pluginsConfig(paths);
  let config = readConfig(paths);
  if (kind === "theme") {
    if (active || cfg.theme === id) {
      config = upsertPlugins(config, { theme: active ? id : null });
      writeConfig(paths, config);
    }
  } else {
    const enabled = cfg.enabled.filter((item) => item !== id);
    if (active) enabled.push(id);
    writeConfig(paths, upsertPlugins(config, { enabled }));
  }
  return pluginState(paths);
}

export function createPluginState(
  paths: SaturnPaths,
  params: Record<string, unknown>,
): PluginState {
  const id = String(params.id ?? "");
  const kind = params.kind;
  if (kind !== "theme" && kind !== "plugin") {
    throw new Error('kind is "theme" or "plugin"');
  }
  createPlugin(paths, id, kind);
  return pluginState(paths);
}
