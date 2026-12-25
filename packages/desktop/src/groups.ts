import type { Project } from "@saturn/protocol";

/** One project as the sidebar shows it: every project with the same repos, on any machine. This machine's come first. */
export interface Group {
  key: string;
  name: string;
  projects: Project[];
}

/** git@github.com:a/b.git, https://github.com/a/b and ssh://git@github.com:22/a/b all name github.com/a/b. */
export function repoKey(url: string): string {
  return url
    .trim()
    .toLowerCase()
    .replace(/^[a-z+]+:\/\//, "")
    .replace(/^[^@/]+@/, "")
    .replace(/^([^/:]+):\d+\//, "$1/")
    .replace(/^([^/:]+):/, "$1/")
    .replace(/\/+$/, "")
    .replace(/\.git$/, "");
}

function keyOf(p: Project): string | null {
  const keys = p.repos.map((r) => (r.remote ? repoKey(r.remote) : null));
  return keys.length && keys.every(Boolean) ? keys.sort().join("\n") : null;
}

/** Projects whose repos have the same origins become one group, on one machine or several. */
export function groupProjects(list: Project[], machineOf: (id: string) => string | null, before: Group[] = []): Group[] {
  const out: Group[] = [];
  const byKey = new Map<string, Group>();
  for (const p of list) {
    const k = keyOf(p);
    const g = k ? byKey.get(k) : undefined;
    if (g) {
      g.projects.push(p);
      continue;
    }
    const fresh: Group = { key: p.id, name: p.name, projects: [p] };
    if (k) byKey.set(k, fresh);
    out.push(fresh);
  }
  for (const g of out) {
    g.projects.sort((a, b) => Number(!!machineOf(a.id)) - Number(!!machineOf(b.id)));
    g.key = g.projects[0].id;
    g.name = g.projects[0].name;
  }
  const old = new Map(before.map((g) => [g.key, g]));
  return out.map((g) => {
    const was = old.get(g.key);
    return was && JSON.stringify(was) === JSON.stringify(g) ? was : g;
  });
}
