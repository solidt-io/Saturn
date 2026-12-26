export type PatchFile = {
  path: string;
  before: string;
  kind: "added" | "deleted" | "renamed" | "modified";
  additions: number;
  deletions: number;
  binary: boolean;
  lines: string[];
};

// Git quotes path names with C escapes, including octal bytes for non-ASCII text.
function pathName(raw: string) {
  const text = raw.split("\t")[0];
  if (!text.startsWith('"')) return text;
  const bytes: number[] = [];
  const encoder = new TextEncoder();
  for (const part of text.slice(1, -1).match(/\\[0-7]{3}|\\.|[^\\]+/g) ?? []) {
    if (/^\\[0-7]{3}$/.test(part)) bytes.push(parseInt(part.slice(1), 8));
    else if (part.startsWith("\\")) {
      const escaped: Record<string, string> = { n: "\n", r: "\r", t: "\t", b: "\b", f: "\f", v: "\v", a: "\x07" };
      bytes.push(...encoder.encode(escaped[part[1]] ?? part[1]));
    } else bytes.push(...encoder.encode(part));
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}
export function splitPatch(diff: string) {
  const files: PatchFile[] = [];
  let file: PatchFile | undefined;
  let hunk = false;
  for (const line of diff.split("\n")) {
    if (line.startsWith("diff --git ")) {
      const header = line.slice(11);
      const parts = /^("(?:\\.|[^"])*"|a\/.*?) ("b\/.*"|b\/.*)$/.exec(header);
      const before = parts ? pathName(parts[1]).slice(2) : header;
      file = {
        before,
        path: parts ? pathName(parts[2]).slice(2) : before,
        kind: "modified",
        additions: 0,
        deletions: 0,
        binary: false,
        lines: [],
      };
      files.push(file);
      hunk = false;
    } else if (file) {
      if (line.startsWith("@@ ")) hunk = true;
      if (hunk) {
        if (!line) continue;
        if (line[0] === "+") file.additions++;
        if (line[0] === "-") file.deletions++;
        file.lines.push(line);
      } else if (line.startsWith("new file mode ")) file.kind = "added";
      else if (line.startsWith("deleted file mode ")) file.kind = "deleted";
      else if (line.startsWith("rename from ")) {
        file.kind = "renamed";
        file.before = pathName(line.slice(12));
      } else if (line.startsWith("rename to ")) file.path = pathName(line.slice(10));
      else if (line.startsWith("--- a/") || line.startsWith('--- "a/')) file.before = pathName(line.slice(4)).slice(2);
      else if (line.startsWith("+++ b/") || line.startsWith('+++ "b/')) file.path = pathName(line.slice(4)).slice(2);
      else if (line.startsWith("Binary files ") || line === "GIT binary patch") file.binary = true;
      else if (line.startsWith("old mode ") || line.startsWith("new mode ")) file.lines.push(line);
    }
  }
  return files;
}
export function numberedLines(file: PatchFile) {
  let old = 0,
    next = 0;
  return file.lines.map((text) => {
    const header = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(text);
    if (header) {
      old = Number(header[1]);
      next = Number(header[2]);
    }
    const mark = text[0];
    return {
      text,
      kind: mark === "+" ? "add" : mark === "-" ? "del" : mark === " " ? "context" : "meta",
      old: mark === "-" || mark === " " ? old++ : null,
      line: mark === "+" || mark === " " ? next++ : null,
    };
  });
}

export type PatchLine = ReturnType<typeof numberedLines>[number];
// Pair a run of removals with its replacements before continuing at the next context line.
export function pairedLines(lines: PatchLine[]) {
  const pairs: { left?: PatchLine; right?: PatchLine }[] = [];
  for (let i = 0; i < lines.length;) {
    const line = lines[i++];
    if (line.kind === "del") {
      let index = pairs.length;
      pairs.push({ left: line });
      while (lines[i]?.kind === "del") pairs.push({ left: lines[i++] });
      while (lines[i]?.kind === "add" && index < pairs.length) pairs[index++].right = lines[i++];
    } else if (line.kind === "add") pairs.push({ right: line });
    else pairs.push({ left: line, right: line });
  }
  return pairs;
}
