import { useState } from "react";
import { Modal, Pressable, ScrollView, Text, View } from "react-native";
import { router } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Path } from "react-native-svg";
import { useColors } from "./theme.ts";
import { useStore } from "./store.ts";
import { Button } from "./ui.tsx";

const actions = [
  ["Talk", "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3 M5 11a7 7 0 0 0 14 0 M12 18v3"],
  ["Tasks", "M4 4h16v16H4z M8 12l3 3 6-7"],
  ["Review", "M6 8a2 2 0 1 0 0-4 2 2 0 0 0 0 4 M6 20a2 2 0 1 0 0-4 2 2 0 0 0 0 4 M6 8v8 M18 20a2 2 0 1 0 0-4 2 2 0 0 0 0 4 M18 16V9a3 3 0 0 0-3-3h-4 M14 3l-3 3 3 3"],
  ["Bots", "M5 7h14a2 2 0 0 1 2 2v10H3V9a2 2 0 0 1 2-2 M12 7V3 M8 12v2 M16 12v2"],
  ["Settled", "M4 14v6h16v-6 M12 3v12 M7 10l5 5 5-5"],
  ["Usage", "M4 20v-6 M12 20V4 M20 20V9"],
] as const;
type Action = (typeof actions)[number][0];

export function HomeActions() {
  const c = useColors();
  const inset = useSafeAreaInsets();
  const machines = useStore((s) => s.machines);
  const [picker, setPicker] = useState<Action>();
  const targets = (action: Action) => Object.values(machines).filter((m) => !m.via || ["Usage", "Review", "Tasks"].includes(action));
  function open(action: Action, machine: string) {
    setPicker(undefined);
    if (action === "Tasks") router.push({ pathname: "/tasks", params: { machine } });
    else if (action === "Review") router.push({ pathname: "/review", params: { machine } });
    else if (action === "Usage") router.push({ pathname: "/usage", params: { machine } });
    else if (action === "Bots") router.push({ pathname: "/bots", params: { machine } });
    else router.push({ pathname: "/settled", params: { machine } });
  }
  return (
    <View style={{ flexDirection: "row", borderTopWidth: 1, borderColor: c.sep, paddingBottom: Math.max(inset.bottom, 8) }}>
      {actions.map(([label, path]) => (
        <Pressable
          key={label}
          accessibilityRole="button"
          style={({ pressed }) => ({
            flex: 1,
            paddingTop: 12,
            paddingBottom: 5,
            gap: 5,
            alignItems: "center",
            opacity: pressed ? 0.55 : 1,
          })}
          onPress={() => {
            if (label === "Talk") return router.push("/voice");
            const choices = targets(label);
            if (choices.length === 1) open(label, choices[0].pairing.name);
            else setPicker(label);
          }}
        >
          <Svg width={22} height={22} viewBox="0 0 24 24">
            <Path d={path} stroke={c.sec} strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" fill="none" />
          </Svg>
          <Text style={{ fontWeight: "500", fontSize: 12, color: c.sec }}>{label}</Text>
        </Pressable>
      ))}
      <Modal visible={!!picker} transparent animationType="slide" onRequestClose={() => setPicker(undefined)}>
        <View style={{ flex: 1, justifyContent: "flex-end", backgroundColor: "#0008" }}>
          <ScrollView
            style={{ flexGrow: 0, maxHeight: "80%", backgroundColor: c.card, borderTopLeftRadius: 22, borderTopRightRadius: 22 }}
            contentContainerStyle={{ padding: 20, paddingBottom: inset.bottom + 20, gap: 12 }}
          >
            <Text style={{ fontSize: 20, fontWeight: "600", color: c.text }}>{picker} · Choose machine</Text>
            {picker &&
              targets(picker).map((m) => (
                <Button key={m.pairing.name} kind="plain" label={m.pairing.name} onPress={() => open(picker, m.pairing.name)} />
              ))}
            <Button label="Cancel" kind="plain" onPress={() => setPicker(undefined)} />
          </ScrollView>
        </View>
      </Modal>
    </View>
  );
}
