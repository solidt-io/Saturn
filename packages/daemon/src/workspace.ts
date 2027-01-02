import { checkFile } from "./diagnostics.ts";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  readdirSync,
  readFileSync,
  realpathSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";
import type { CatalogService } from "./catalog.ts";
import { handleTransfer } from "./transfer.ts";

const LIMIT = 2 * 1024 * 1024;

function git(cwd: string, args: string[]): string {
  return execFileSync(
    "git",
    ["--no-lazy-fetch", "--literal-pathspecs", ...args],
    { cwd, maxBuffer: 32 * 1024 * 1024, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
  );
}

function inside(root: string, path: string): string {
  const base = realpathSync(root);
  const target = resolve(path);
  const rel = relative(base, target);
  if (rel.startsWith("..") || resolve(base, rel) !== target) {
    throw new Error("Choose a path inside this session's working directory");
  }
  return existsSync(target) ? realpathSync(target) : target;
}

function revision(text: string): string {
  return createHash("sha256").update(text).digest("hex");
}

function readText(path: string): string {
  const text = readFileSync(path, "utf8");
  if (text.length > LIMIT || text.includes("\0")) {
    throw new Error("Only UTF-8 text files up to 2 MiB can be edited");
  }
  return text;
}

/** Editor and working-tree review for a session cwd. */
export class WorkspaceService {
  private readonly catalog: CatalogService;

  constructor(catalog: CatalogService) {
    this.catalog = catalog;
  }

  supports(method: string): boolean {
    return (
      method === "editor.check" ||
      method === "editor.tools" ||
      method === "editor.list" ||
      method === "editor.read" ||
      method === "editor.save" ||
      method === "editor.search" ||
      method === "sessions.changes" ||
      method === "workspace.transfer"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "editor.tools") return ["nvim","texlab","nil","nixd","typescript-language-server","yaml-language-server","vscode-json-language-server","lua-language-server","rust-analyzer","pyright-langserver","ruff","biome","eslint","chktex"].map(name=>({name,path:Bun.which(name)}));
    if (method === "workspace.transfer") return await handleTransfer(this.catalog, params);
    if (method === "sessions.changes") {
      const session = this.catalog.session(String(params.id ?? ""));
      return this.changes(
        session.cwd,
        typeof params.path === "string" ? params.path : undefined,
      );
    }
    const session = this.catalog.session(String(params.sessionId ?? ""));
    const path = String(params.path ?? "");
    switch (method) {
      case "editor.check": {
        const file=inside(session.cwd,resolve(session.cwd,path));
        if(!statSync(file).isFile() || typeof params.text!=="string" || params.text.length>LIMIT) throw new Error("Invalid file");
        return checkFile(session.cwd,file,params.text);
      }
      case "editor.list":
        return this.list(session.cwd, path);
      case "editor.read":
        return this.read(
          session.cwd,
          path,
          typeof params.revision === "string" ? params.revision : undefined,
        );
      case "editor.save":
        return this.save(
          session.cwd,
          path,
          String(params.revision ?? ""),
          String(params.text ?? ""),
        );
      case "editor.search":
        return this.search(session.cwd, String(params.query ?? ""));
      default:
        throw new Error(`Unknown workspace method: ${method}`);
    }
  }

  private list(cwd: string, path: string) {
    const dir = inside(cwd, join(cwd, path || "."));
    if (!statSync(dir).isDirectory()) throw new Error("Choose a directory inside the session");
    return readdirSync(dir, { withFileTypes: true })
      .filter((entry) => entry.name !== ".git" && (entry.isDirectory() || entry.isFile()))
      .map((entry) => ({ name: entry.name, directory: entry.isDirectory() }))
      .sort((a, b) => Number(a.directory) - Number(b.directory) || a.name.localeCompare(b.name));
  }

  private read(cwd: string, path: string, known?: string) {
    const file = inside(cwd, path.startsWith("/") ? path : join(cwd, path));
    if (!statSync(file).isFile()) {
      throw new Error("Choose a regular file in this session's working directory");
    }
    const text = readText(file);
    const current = revision(text);
    const readOnly = (statSync(file).mode & 0o222) === 0;
    if (known === current) return { unchanged: true, revision: current, readOnly };
    return { text, revision: current, readOnly };
  }

  private save(cwd: string, path: string, known: string, text: string) {
    const file = inside(cwd, path.startsWith("/") ? path : join(cwd, path));
    if ((statSync(file).mode & 0o222) === 0) {
      throw new Error("File is read-only. Your edits have not been saved.");
    }
    const original = readText(file);
    if (revision(original) !== known) {
      throw new Error("File changed on disk. Compare with disk before saving.");
    }
    if (text.length > LIMIT || text.includes("\0")) throw new Error("Invalid or oversized text");
    writeFileSync(file, text);
    return { revision: revision(text) };
  }

  private search(cwd: string, query: string) {
    if (!query.trim() || query.length > 1024 || /[\n\r\0]/.test(query)) {
      throw new Error("Enter one line of search text");
    }
    let output = "";
    try {
      output = execFileSync(
        "rg",
        [
          "--no-heading",
          "--with-filename",
          "--line-number",
          "--null",
          "--fixed-strings",
          "--ignore-case",
          "--color=never",
          "--max-filesize=2M",
          "--max-count=50",
          "--",
          query,
          ".",
        ],
        { cwd, maxBuffer: 32 * 1024 * 1024, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
      );
    } catch (error) {
      const status = (error as { status?: number }).status;
      if (status !== 1) {
        output = execFileSync(
          "git",
          ["grep", "-I", "-n", "-z", "-F", "-i", "--untracked", "--exclude-standard", "-e", query, "--", "."],
          { cwd, maxBuffer: 32 * 1024 * 1024, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
        );
      }
    }
    const matches: { path: string; line: number; text: string }[] = [];
    for (const row of output.split("\n")) {
      if (!row) continue;
      const nul = row.indexOf("\0");
      const rest = nul >= 0 ? row.slice(nul + 1) : row;
      const path = (nul >= 0 ? row.slice(0, nul) : row.split(":")[0] ?? "").replace(/^\.\//, "");
      const lineMatch = /^(\d+)\0?(.*)$/.exec(nul >= 0 ? rest : row.slice(path.length + 1));
      if (!path || !lineMatch) continue;
      matches.push({
        path,
        line: Number(lineMatch[1]),
        text: (lineMatch[2] ?? "").replace(/^\0/, "").replace(/^:/, ""),
      });
    }
    return matches;
  }

  private changes(cwd: string, path?: string) {
    const hasHead = (() => {
      try {
        git(cwd, ["rev-parse", "--verify", "HEAD"]);
        return true;
      } catch {
        return false;
      }
    })();
    const base = hasHead ? "HEAD" : "--cached";
    if (path) {
      if (!path || path.split("/").some((part) => part === ".." || part === "")) {
        throw new Error("Invalid change path");
      }
      const patch = git(cwd, [
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-color",
        "--relative",
        base,
        "--",
        path,
      ]);
      if (patch) return patch;
      const untracked = git(cwd, [
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
        "--",
        path,
      ]);
      if (untracked !== `${path}\0`) throw new Error("Change no longer present");
      const text = readText(inside(cwd, join(cwd, path)));
      return text
        .replace(/\n$/, "")
        .split("\n")
        .map((line) => `+${line}\n`)
        .join("");
    }
    const files: {
      path: string;
      added: number | null;
      removed: number | null;
      newFile?: boolean;
    }[] = [];
    const numstat = git(cwd, [
      "diff",
      "--no-ext-diff",
      "--no-textconv",
      "--no-renames",
      "--no-color",
      "--relative",
      "--numstat",
      "-z",
      base,
      "--",
      ".",
    ]);
    for (const row of numstat.split("\0")) {
      if (!row) continue;
      const [added, removed, file] = row.split("\t");
      if (!file) continue;
      files.push({
        path: file,
        added: added === "-" ? null : Number(added),
        removed: removed === "-" ? null : Number(removed),
      });
    }
    for (const file of git(cwd, [
      "ls-files",
      "--others",
      "--exclude-standard",
      "-z",
      "--",
      ".",
    ]).split("\0")) {
      if (file) files.push({ path: file, added: null, removed: null, newFile: true });
    }
    return { files: files.slice(0, 500), total: files.length };
  }
}

export function gitBranches(path: string) {
  const run = (args: string[]) => {
    try {
      return git(path, args).trim();
    } catch {
      return "";
    }
  };
  const current = run(["symbolic-ref", "--quiet", "--short", "HEAD"]) || null;
  const listed = run([
    "for-each-ref",
    "--sort=-committerdate",
    "--format=%(refname:short)",
    "refs/heads",
    "refs/remotes",
  ]);
  return {
    current,
    default: current,
    branches: listed ? listed.split("\n").filter(Boolean) : [],
  };
}

export function pathExists(path: string): boolean {
  return existsSync(path);
}
