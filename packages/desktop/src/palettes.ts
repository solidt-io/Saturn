export type ThemePreset = "saturn-mono" | "saturn-planet" | "saturn" | "grove" | "ocean" | "ember" | "iris";

export function themePreset(value: unknown): ThemePreset {
  if (value === "better-t3-planet") return "saturn-planet";
  return THEME_PRESETS.find(t => t.id === value)?.id ?? "saturn-mono";
}

export interface ThemePresetMeta {
  id: ThemePreset;
  name: string;
  description: string;
  planet?: boolean;
  swatches: {
    dark: { side: string; bg: string; surface: string; acc: string; text: string };
    light: { side: string; bg: string; surface: string; acc: string; text: string };
  };
}

export const THEME_PRESETS: readonly ThemePresetMeta[] = [
  {
    id: "saturn-mono",
    name: "Saturn Mono",
    description: "Quiet monochrome. Black, white and gray so color means something.",
    swatches: {
      dark: { side: "#08090a", bg: "#0c0d0f", surface: "#16171a", acc: "#e1e2e4", text: "#f0f0f1" },
      light: { side: "#f3f3f5", bg: "#fafafb", surface: "#ffffff", acc: "#1d1e21", text: "#1b1c1f" },
    },
  },
  {
    id: "saturn-planet",
    name: "Saturn Planet",
    description: "A soft planetary horizon behind conversations, tasks and docs.",
    planet: true,
    swatches: {
      dark: { side: "#08090a", bg: "#0c0d0f", surface: "#16171a", acc: "#e1e2e4", text: "#f0f0f1" },
      light: { side: "#f3f3f5", bg: "#fafafb", surface: "#ffffff", acc: "#1d1e21", text: "#1b1c1f" },
    },
  },
  {
    id: "saturn",
    name: "Saturn Classic",
    description: "Saturn's original slate palette with cool blue accents.",
    swatches: {
      dark: { side: "#0b0c0e", bg: "#101113", surface: "#181a1d", acc: "#69adff", text: "#f3f5f7" },
      light: { side: "#eeeef0", bg: "#ffffff", surface: "#f3f3f5", acc: "#1463c6", text: "#1d1d1f" },
    },
  },
  {
    id: "grove",
    name: "Grove",
    description: "Calm pine-tinted neutrals with muted forest green accents.",
    swatches: {
      dark: { side: "#090d0b", bg: "#0e1310", surface: "#161e19", acc: "#59c98d", text: "#edf4ef" },
      light: { side: "#eef3ef", bg: "#f8fbf9", surface: "#ffffff", acc: "#1e7a4c", text: "#16211a" },
    },
  },
  {
    id: "ocean",
    name: "Ocean",
    description: "Deep nautical slate with crisp cyan highlights.",
    swatches: {
      dark: { side: "#080c11", bg: "#0d1219", surface: "#151d28", acc: "#4cc2ff", text: "#edf3fa" },
      light: { side: "#edf3f8", bg: "#f8fbfe", surface: "#ffffff", acc: "#0969a2", text: "#13202e" },
    },
  },
  {
    id: "ember",
    name: "Ember",
    description: "Warm charcoal with amber highlights.",
    swatches: {
      dark: { side: "#0d0a09", bg: "#130f0d", surface: "#1e1815", acc: "#f09a56", text: "#f6efe9" },
      light: { side: "#f5f0ec", bg: "#fcf9f7", surface: "#ffffff", acc: "#b95216", text: "#241914" },
    },
  },
  {
    id: "iris",
    name: "Iris",
    description: "Soft ink neutrals with violet accents.",
    swatches: {
      dark: { side: "#0b0a10", bg: "#100f17", surface: "#191724", acc: "#b592ff", text: "#f2f0fa" },
      light: { side: "#f2f0f8", bg: "#faf9fd", surface: "#ffffff", acc: "#6b42c9", text: "#1d1829" },
    },
  },
];
