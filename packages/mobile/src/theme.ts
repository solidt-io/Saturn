import { Platform, useColorScheme } from "react-native";

// The desktop's colours (packages/desktop/src/styles.css), so both apps look like one.
const dark = {
  bg: "#1c1c1e",
  card: "#2c2c2f",
  card2: "#3a3a3d",
  text: "#f5f5f7",
  sec: "rgba(235, 235, 245, 0.62)",
  ter: "rgba(235, 235, 245, 0.34)",
  sep: "rgba(255, 255, 255, 0.085)",
  fill: "rgba(120, 120, 128, 0.24)",
  code: "#161618",
  green: "#32d74b",
  red: "#ff453a",
  orange: "#ff9f0a",
  acc: "#0a84ff",
  onAcc: "#ffffff",
  userBubble: "#0a84ff",
};

export type Colors = typeof dark;

const light: Colors = {
  bg: "#ffffff",
  card: "#f3f3f5",
  card2: "#e8e8ed",
  text: "#1d1d1f",
  sec: "rgba(60, 60, 67, 0.64)",
  ter: "rgba(60, 60, 67, 0.36)",
  sep: "rgba(0, 0, 0, 0.09)",
  fill: "rgba(120, 120, 128, 0.16)",
  code: "#f5f5f7",
  green: "#28b446",
  red: "#ff3b30",
  orange: "#ff9500",
  acc: "#007aff",
  onAcc: "#ffffff",
  userBubble: "#007aff",
};

export function useColors(): Colors {
  return useColorScheme() === "light" ? light : dark;
}

export const mono = Platform.OS === "ios" ? "Menlo" : "monospace";
