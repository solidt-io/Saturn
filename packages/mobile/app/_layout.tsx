import { useEffect } from "react";
import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { KeyboardProvider } from "react-native-keyboard-controller";
import { startUpdates } from "../src/updates.ts";
import { startPush } from "../src/push.ts";
import { start } from "../src/store.ts";
import { useColors, useScheme, restoreTheme } from "../src/theme.ts";

// A notification opens a session straight away; the session list stays under it to go back to.
export const unstable_settings = { initialRouteName: "index" };

export default function Layout() {
  const c = useColors();
  const scheme = useScheme();
  useEffect(() => {
    void restoreTheme().catch(() => {});
    void start();
    void startPush();
    void startUpdates();
  }, []);
  const base = scheme === "light" ? DefaultTheme : DarkTheme;
  return (
    <KeyboardProvider>
      <ThemeProvider value={{ ...base, colors: { ...base.colors, background: c.bg, card: c.bg, text: c.text, border: c.sep, primary: c.acc } }}>
        <StatusBar style={scheme === "dark" ? "light" : "dark"} />
        <Stack screenOptions={{ headerShadowVisible: false, headerTitleAlign: "center", contentStyle: { backgroundColor: c.bg } }}>
          <Stack.Screen name="index" options={{ title: "Projects" }} />
          <Stack.Screen name="session/[machine]/[id]" options={{ title: "" }} />
          <Stack.Screen name="new" options={{ title: "New thread", presentation: "modal" }} />
          <Stack.Screen name="pair" options={{ title: "Pair a machine", presentation: "modal" }} />
          <Stack.Screen name="machines" options={{ title: "Machines" }} />
          <Stack.Screen name="voice" options={{ title: "Talk" }} />
          <Stack.Screen name="notifications" options={{ title: "Notifications" }} />
        </Stack>
      </ThemeProvider>
    </KeyboardProvider>
  );
}
