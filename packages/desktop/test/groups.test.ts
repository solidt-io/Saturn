import { describe, expect, it } from "bun:test";
import type { Project } from "@saturn/protocol";
import { groupProjects, repoKey } from "../src/groups.ts";

const project = (id: string, name: string, ...remotes: (string | undefined)[]): Project => ({
  id,
  name,
  repos: remotes.map((remote, i) => ({ name: `r${i}`, path: `/p/${id}/${i}`, remote })),
  wiki: null,
  createdAt: 0,
  hidden: [],
});

describe("repoKey", () => {
  it("names a repo the same over ssh, scp and https", () => {
    const keys = ["git@github.com:Solidt-io/Saturn.git", "https://github.com/solidt-io/Saturn", "ssh://git@github.com:22/solidt-io/saturn.git/"].map(repoKey);
    expect(new Set(keys)).toEqual(new Set(["github.com/solidt-io/saturn"]));
  });
});

describe("groupProjects", () => {
  const owner: Record<string, string> = { b: "odin", c: "odin", d: "loki" };
  const machineOf = (id: string) => owner[id] ?? null;

  it("joins the same repos on different machines, this machine's first", () => {
    const g = groupProjects(
      [project("b", "saturn-odin", "git@github.com:x/saturn.git"), project("a", "Saturn", "https://github.com/x/saturn"), project("d", "other", "git@h:x/o")],
      machineOf,
    );
    expect(g.map((x) => [x.key, x.name, x.projects.map((p) => p.id)])).toEqual([
      ["a", "Saturn", ["a", "b"]],
      ["d", "other", ["d"]],
    ]);
  });

  it("keeps projects apart without an origin or with other repos", () => {
    const g = groupProjects(
      [
        project("a", "one", undefined),
        project("b", "one", undefined),
        project("x", "pair", "git@h:x/a", "git@h:x/b"),
        project("c", "pair", "git@h:x/a"),
      ],
      machineOf,
    );
    expect(g.map((x) => x.projects.map((p) => p.id))).toEqual([["a"], ["b"], ["x"], ["c"]]);
  });

  it("joins the same repo added twice on one machine", () => {
    const g = groupProjects([project("y", "dup", "git@h:x/d"), project("c", "dup on odin", "git@h:x/d"), project("z", "dup", "git@h:x/d")], machineOf);
    expect(g.map((x) => [x.key, x.projects.map((p) => p.id)])).toEqual([["y", ["y", "z", "c"]]]);
  });

  it("hands back the groups that did not change, so their rows stay in place", () => {
    const [a, d] = [project("a", "one", "git@h:x/one"), project("d", "two", "git@h:x/two")];
    const before = groupProjects([a, d], machineOf);
    const after = groupProjects([{ ...a }, { ...d, name: "renamed" }, project("c", "new")], machineOf, before);
    expect(after[0]).toBe(before[0]);
    expect(after.map((g) => g.name)).toEqual(["one", "renamed", "new"]);
  });
});
