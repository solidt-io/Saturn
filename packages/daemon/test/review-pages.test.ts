import { expect, test } from "bun:test";
import { splitPatch } from "@saturn/protocol/reviewDiff";
import { githubFilePatch } from "../src/forge.ts";

test("GitHub file pages preserve unusual names, absent patches and line counts", () => {
  const files = splitPatch(githubFilePatch([
    {filename: 'ny "fil".ts', previous_filename: "før.ts", status: "renamed", patch: "@@ -1 +1 @@\n-old\n+new"},
    {filename: "logo.png", status: "added"},
    {filename: "old.txt", status: "removed", patch: "@@ -1 +0,0 @@\n-removed"},
  ]));
  expect(files).toHaveLength(3);
  expect(files[0]).toMatchObject({path: 'ny "fil".ts', before: "før.ts", kind: "renamed", additions: 1, deletions: 1});
  expect(files[1]).toMatchObject({path: "logo.png", binary: true, kind: "added"});
  expect(files[2]).toMatchObject({kind: "deleted", deletions: 1});
});
