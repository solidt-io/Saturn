export type WindowCommand =
  | { do: "focus" | "move"; dir: "Left" | "Right" | "Up" | "Down" }
  | { do: "pane"; index: number }
  | { do: "resize"; step: number }
  | { do: "tab"; step: 1 | -1 }
  | { do: "next" | "terminal" | "editor" | "zoom" | "layout" | "close" | "leave" };

const LETTERS = { h: "Left", j: "Down", k: "Up", l: "Right" } as const;
const ARROWS = { ArrowLeft: "Left", ArrowDown: "Down", ArrowUp: "Up", ArrowRight: "Right" } as const;
const PLAIN: Record<string, WindowCommand> = {
  "+": { do: "resize", step: 5 },
  "=": { do: "resize", step: 5 },
  "-": { do: "resize", step: -5 },
  n: { do: "tab", step: 1 },
  p: { do: "tab", step: -1 },
  tab: { do: "next" },
  t: { do: "terminal" },
  e: { do: "editor" },
  z: { do: "zoom" },
  " ": { do: "layout" },
  x: { do: "close" },
  q: { do: "leave" },
  escape: { do: "leave" },
  enter: { do: "leave" },
};

export function windowCommand(e: Pick<KeyboardEvent, "key" | "code" | "shiftKey">): WindowCommand | null {
  const digit = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
  if (digit) return { do: "pane", index: Number(digit[1]) - 1 };
  const key = e.key.toLowerCase();
  const dir = ARROWS[e.key as keyof typeof ARROWS] ?? LETTERS[key as keyof typeof LETTERS];
  if (dir) return { do: e.shiftKey ? "move" : "focus", dir };
  return PLAIN[key] ?? null;
}
