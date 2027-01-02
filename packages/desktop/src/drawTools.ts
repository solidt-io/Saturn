export const drawTools = [
  { id: "pen", label: "Pen", icon: "pencil", key: "P" },
  { id: "highlight", label: "Highlighter", icon: "highlight", key: "H" },
  { id: "temporary", label: "Highlight for 10 seconds", icon: "clock", key: "T" },
  { id: "arrow", label: "Arrow", icon: "arrow", key: "A" },
  { id: "box", label: "Box", icon: "box", key: "B" },
  { id: "eraser", label: "Eraser", icon: "eraser", key: "E" },
] as const;

export type DrawTool = (typeof drawTools)[number]["id"];
