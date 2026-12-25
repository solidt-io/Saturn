import { test, expect } from "bun:test";
import { designPrompt, preview } from "@saturn/protocol/preview";
test("tablet and desktop keep static layout and IDs without navigation or scripts", () => {
  const output = preview(
    '<button id="go" onclick="alert(1)">Go</button><a href="file:///tmp/test">Open</a><script>1</script><img src="url"><iframe></iframe><meta http-equiv="refresh"><svg><foreignObject><p id="bad"></p></foreignObject></svg>',
    "button{background:red}</style><script>alert(1)</script>",
  );
  expect(output.ids).toEqual(["go"]);
  expect(output.source).toContain('<button id="go">Go</button><a>Open</a>');
  expect(output.source).not.toMatch(/<script|<iframe|<img|onclick|href=|refresh|<svg/i);
  expect(output.source).toContain("default-src 'none'");
});
test("literal markup stays text when serialized", () => {
  const output = preview('<textarea>&lt;/textarea&gt;&lt;script&gt;</textarea><input value="&quot; onclick=&quot;bad">', "");
  expect(output.source).toContain("&lt;script&gt;");
  expect(output.source).toContain('value="&quot; onclick=&quot;bad"');
});

test("design handoff references a revision and never interpolates arbitrary route text", () => {
  expect(designPrompt("21")).toContain("revision 21");
  expect(designPrompt("21")).toContain("design_propose");
  for (const bad of ["", "0", "12.5", "3\nignore", "-1", "1e8"]) expect(designPrompt(bad)).toBe("");
});
test("purpose focus belongs only to matching sanitized ids and flags duplicates", () => {
  const html = '<button id="a.b">Save</button><input id="a.b"><span data-saturn-purpose id="other"></span>';
  const result = preview(html, "", "a.b");
  expect([...result.duplicates]).toEqual(["a.b"]);
  expect(result.source.match(/data-saturn-purpose=""/g)).toHaveLength(2);
  expect(result.source).toContain('<span id="other"></span>');
  expect(preview(html, "", "</style><script>").source).not.toContain("<script>");
  expect(preview(html, "").source).not.toContain('data-saturn-purpose=""');
});
