import { describe, expect, it } from "bun:test";
import type { DesignComponent, DesignComponentKind } from "../src/index.ts";
import { CANVAS_HEIGHT, CANVAS_WIDTH, validateComponents, visualSource } from "../src/visual.ts";

function component(kind: DesignComponentKind = "button"): DesignComponent {
  return {
    id: "visual-button-1",
    kind,
    text: "Gem & fortsæt <sikkert>",
    x: 40,
    y: 50,
    w: 240,
    h: 64,
  };
}

describe("visual design components", () => {
  it("escapes text and keeps component geometry", () => {
    const output = visualSource([component()]);
    expect(output.html).toContain("Gem &amp; fortsæt &lt;sikkert&gt;");
    expect(output.html).toContain('type="button"');
    expect(output.css).toContain("left: 40px");
    expect(output.css).toContain("width: 240px");
  });

  it("supports buttons, inputs and text with escaped input values", () => {
    const rows = [
      component("button"),
      { ...component("input"), id: "visual-input-2", text: 'Say "hello" & <goodbye>' },
      { ...component("text"), id: "visual-text-3", text: "En <note> & en tekst" },
    ];
    const output = visualSource(rows);
    expect(output.html).toContain("<input");
    expect(output.html).toContain("Say &quot;hello&quot; &amp; &lt;goodbye&gt;");
    expect(output.html).toContain("En &lt;note&gt; &amp; en tekst");
    expect(validateComponents(rows)).toBeUndefined();
  });

  it("rejects duplicate ids and components outside the canvas", () => {
    const duplicate = component("text");
    expect(validateComponents([component(), duplicate])).toBe("Visual component ids must be unique and url-safe");
    const outside = { ...component("text"), id: "visual-text-2", x: CANVAS_WIDTH - 100, w: 200 };
    expect(validateComponents([component(), outside])).toContain("outside");
    const tooLow = { ...component("text"), id: "visual-text-3", y: CANVAS_HEIGHT - 10, h: 20 };
    expect(validateComponents([tooLow])).toContain("outside");
  });

  it("rejects invalid geometry, ids and text limits", () => {
    expect(validateComponents([{ ...component(), x: 1.5 }])).toBe("Visual component geometry must use integers");
    expect(validateComponents([{ ...component(), id: "not url safe" }])).toContain("url-safe");
    expect(validateComponents([{ ...component(), w: 0 }])).toContain("outside");
    expect(validateComponents([{ ...component(), text: "æ".repeat(2049) }])).toBe("Visual component text is too long");
  });

  it("does not generate a source document for invalid components", () => {
    expect(() => visualSource([{ ...component(), id: "duplicate" }, { ...component(), id: "duplicate" }])).toThrow(
      "Visual component ids must be unique and url-safe",
    );
  });
});
