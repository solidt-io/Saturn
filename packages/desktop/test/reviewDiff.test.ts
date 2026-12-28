import { expect, test } from "bun:test";
import { numberedLines, pairedLines, splitPatch } from "../src/reviewDiff.ts";

test("maps unified and split line links across replacements and separate hunks", () => {
  const [file] = splitPatch(`diff --git a/a b/a
--- a/a
+++ b/a
@@ -2,4 +2,5 @@ heading
 keep
-first
-second
+one
+two
+++ three
 end
@@ -20 +21 @@
-tail
+new
\\ No newline at end of file
`);
  expect(file).toMatchObject({ path: "a", additions: 4, deletions: 3 });
  const rows = numberedLines(file);
  expect(rows.filter((r) => r.line).map((r) => r.line)).toEqual([2, 3, 4, 5, 6, 21]);
  const pairs = pairedLines(rows);
  expect(pairs.filter((r) => r.left?.kind === "del").map((r) => [r.left?.old, r.right?.line])).toEqual([
    [3, 3],
    [4, 4],
    [20, 21],
  ]);
  expect(pairs.find((r) => r.right?.line === 5)?.left).toBeUndefined();
  expect(pairs.at(-1)?.right?.line).toBeNull();
});

test("handles renames, deleted files, quoted Unicode, spaces and binary files", () => {
  const files = splitPatch(String.raw`diff --git a/first name b/last name
similarity index 100%
rename from first name
rename to last name
diff --git "a/\303\270.txt" "b/\303\270.txt"
deleted file mode 100644
--- "a/\303\270.txt"
+++ /dev/null
@@ -1 +0,0 @@
-removed
diff --git a/logo.png b/logo.png
new file mode 100644
Binary files /dev/null and b/logo.png differ`);
  expect(files.map((f) => [f.kind, f.path, f.binary])).toEqual([
    ["renamed", "last name", false],
    ["deleted", "ø.txt", false],
    ["added", "logo.png", true],
  ]);
  expect(files[0].before).toBe("first name");
  expect(numberedLines(files[1])[1]).toMatchObject({ old: 1, line: null });
});
