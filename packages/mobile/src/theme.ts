import { useSyncExternalStore } from "react";
import * as SecureStore from "expo-secure-store";
import { Platform, useColorScheme } from "react-native";

// The desktop's colours (packages/desktop/src/styles.css), so both apps look like one.
const dark = {
  bg: "#0e0f11",
  card: "#181a1d",
  card2: "#22252a",
  text: "#f3f5f7",
  sec: "#b7bdc6",
  ter: "#9099a5",
  sep: "#ffffff20",
  fill: "#ffffff14",
  code: "#090a0b",
  green: "#63deb0",
  red: "#ff8598",
  orange: "#ffb678",
  acc: "#69adff",
  onAcc: "#041628",
  userBubble: "#193453",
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
  acc: "#1463c6",
  onAcc: "#ffffff",
  userBubble: "#deedff",
};

export function useColors(): Colors {
  return useScheme() === "light" ? light : dark;
}

export const mono = Platform.OS === "ios" ? "Menlo" : "monospace";

export type ThemePreference = "dark" | "light" | "system";

let preference: ThemePreference = "dark";
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
export function usePreference() {
  return useSyncExternalStore(subscribe, () => preference);
}
export function useScheme() {
  const selected = usePreference();
  const system = useColorScheme();
  return selected === "system" ? (system ?? "dark") : selected;
}
function apply(value: ThemePreference) {
  preference = value;
  for (const listener of listeners) listener();
}
export async function restoreTheme() {
  const saved = await SecureStore.getItemAsync("saturn.theme");
  if (saved === "system" || saved === "light" || saved === "dark") apply(saved);
}
export async function chooseTheme(value: ThemePreference) {
  await SecureStore.setItemAsync("saturn.theme", value);
  apply(value);
}
