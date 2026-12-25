import { describe, expect, it } from "bun:test";
import { spans } from "../src/markdown.ts";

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
