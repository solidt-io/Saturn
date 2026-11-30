import { Alert, FlatList, Pressable, StyleSheet, Text, View } from "react-native";
import { Stack, router } from "expo-router";
import { forget, pushSupported, usePush } from "../src/push.ts";
import { useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Button, HeaderButton } from "../src/ui.tsx";

export default function Machines() {
  const c = useColors();
  const machines = useStore((s) => s.machines);
  const list = Object.values(machines);
  const on = usePush().settings.on;
  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen options={{ headerRight: () => <HeaderButton label="Pair" onPress={() => router.push("/pair")} /> }} />
      <FlatList
        data={list}
        keyExtractor={(m) => m.pairing.name}
        contentContainerStyle={{ padding: 16, gap: 12 }}
        ListHeaderComponent={
          pushSupported ? (
            <Pressable
              onPress={() => router.push("/notifications")}
              accessibilityRole="button"
              style={({ pressed }) => [s.card, s.link, { backgroundColor: c.card, opacity: pressed ? 0.7 : 1 }]}
            >
              <Text style={{ color: c.text, fontSize: 17, flex: 1 }}>Notifications</Text>
              <Text style={{ color: c.sec, fontSize: 15 }}>{on ? "On" : "Off"} ›</Text>
            </Pressable>
          ) : undefined
        }
        ListEmptyComponent={<Text style={{ color: c.sec, textAlign: "center", padding: 24 }}>No machines yet.</Text>}
        renderItem={({ item: m }) => {
          const state = m.conn === "open" ? "Connected" : m.conn === "connecting" ? "Connecting…" : (m.error ?? "Offline");
          return (
            <View style={[s.card, { backgroundColor: c.card }]}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                <View style={[s.dot, { backgroundColor: m.conn === "open" ? c.green : m.conn === "connecting" ? c.orange : c.red }]} />
                <Text style={{ color: c.text, fontSize: 17, fontWeight: "600", flex: 1 }}>{m.pairing.name}</Text>
                {m.hello && <Text style={{ color: c.ter, fontSize: 13 }}>saturnd {m.hello.version}</Text>}
              </View>
              <Text selectable style={{ color: c.sec, fontSize: 14 }}>
                {m.pairing.url}
              </Text>
              <Text style={{ color: m.conn === "open" ? c.sec : c.red, fontSize: 14 }}>{state}</Text>
              <Button
                kind="danger"
                label="Forget"
                onPress={() =>
                  Alert.alert(`Forget ${m.pairing.name}?`, "The phone drops its token. Pair again from Settings › Phone or with saturn pair.", [
                    { text: "Cancel", style: "cancel" },
                    { text: "Forget", style: "destructive", onPress: () => void forget(m.pairing.name) },
                  ])
                }
              />
            </View>
          );
        }}
      />
    </View>
  );
}

const s = StyleSheet.create({
  card: { borderRadius: 14, padding: 14, gap: 8 },
  dot: { width: 9, height: 9, borderRadius: 5 },
  link: { flexDirection: "row", alignItems: "center" },
});
