import { describe, expect, it, test } from "bun:test";
import { blocks, spans } from "../src/markdown.ts";

describe("images in markdown", () => {
  it("finds image files, also with spaces, brackets, a title or a file URL", () => {
    expect(spans("See ![the shot](out/a.png) now")).toEqual([
      { t: "text", text: "See " },
      { t: "image", path: "out/a.png", alt: "the shot" },
      { t: "text", text: " now" },
    ]);
    expect(spans("![](/tmp/my shot (2).png)")).toEqual([{ t: "image", path: "/tmp/my shot (2).png", alt: "" }]);
    expect(spans('![a](</tmp/my shot.png> "Title")')).toEqual([{ t: "image", path: "/tmp/my shot.png", alt: "a" }]);
    expect(spans("![a](file:///tmp/my%20shot.png)")).toEqual([{ t: "image", path: "/tmp/my shot.png", alt: "a" }]);
  });

  it("links to a web image instead of loading it", () => {
    expect(spans("![logo](https://x.test/a.png)")).toEqual([{ t: "link", href: "https://x.test/a.png", kids: [{ t: "text", text: "logo" }] }]);
  });

  it("leaves code, links and emphasis as they were", () => {
    expect(spans("`![a](b.png)`")).toEqual([{ t: "code", text: "![a](b.png)" }]);
    expect(spans("**b** [l](https://x.test) *e*").map((s) => s.t)).toEqual(["strong", "text", "link", "text", "em"]);
  });
});

test("math survives Markdown emphasis and table separators", () => {
  const [table] = blocks("| Task | Answer |\n|---|---|\n| $L_1$ | $|x| \\le p$ |");
  if (table.t !== "table") throw new Error("expected table");
  expect(table.rows).toEqual([["$L_1$", "$|x| \\le p$"]]);
  expect(spans("**$L_1$**")).toEqual([{ t: "strong", kids: [{ t: "math", text: "$L_1$" }] }]);
  for (const text of ["$a^pb^pc^p$", "$S \\to TC$", "\\(x_1\\)", "$$x$$", "\\[x\\]"]) {
    expect(spans(text)).toEqual([{ t: "math", text }]);
  }
});

test("code, prices, escaped dollars and partial formulas stay literal", () => {
  for (const text of ["$5 and $10", "\\$x$", "$x_1", "$$x$", "\\(x"]) {
    expect(spans(text)).toEqual([{ t: "text", text }]);
  }
  expect(spans("`$x$`")).toEqual([{ t: "code", text: "$x$" }]);
  expect(blocks("```tex\n$$\nx\n$$\n```")).toEqual([{ t: "code", lang: "tex", text: "$$\nx\n$$" }]);
});

test("multiline displays stay together between paragraphs", () => {
  for (const text of ["$$\nx\n- y\n$$", "\\[\nx\n+ y\n\\]"]) {
    expect(blocks("before\n" + text + "\nafter")).toEqual([
      { t: "p", text: "before" }, { t: "math", text }, { t: "p", text: "after" },
    ]);
  }
});
