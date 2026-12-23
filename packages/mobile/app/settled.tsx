import { useEffect, useState } from "react";
import { FlatList, TextInput, Text, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { useIsFocused } from "expo-router/react-navigation";
import type { Session } from "@saturn/protocol";
import { ago } from "@saturn/protocol/format";
import { call, useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button } from "../src/ui.tsx";

export default function Settled() {
  const { machine } = useLocalSearchParams<{ machine: string }>();
  const m = useStore((s) => s.machines[machine]);
  const focused = useIsFocused();
  const c = useColors();
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<Session[]>();
  const [error, setError] = useState("");
  useEffect(() => {
    if (!focused || m?.conn !== "open") return;
    let active = true;
    setError("");
    setRows(undefined);
    const timer = setTimeout(
      () =>
        void call(machine, "sessions.search", { query, settledOnly: true, limit: 200 }).then(
          (hits) => {
            if (active) setRows(hits.map((h) => h.session).filter((s) => s.settledAt));
          },
          (e) => active && setError(String(e)),
        ),
      180,
    );
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [machine, m?.conn, focused, query]);
  return (
    <View style={{ flex: 1, paddingHorizontal: 16, gap: 12 }}>
      <Stack.Screen options={{ title: "Settled" }} />
      <TextInput
        accessibilityLabel="Search settled threads"
        value={query}
        onChangeText={setQuery}
        placeholder="Search titles and summaries"
        placeholderTextColor={c.ter}
        style={{ padding: 14, backgroundColor: c.card, color: c.text, borderRadius: 12, fontSize: 16 }}
      />
      {m?.conn !== "open" ? (
        <Banner text={machine + " is offline"} tone="info" />
      ) : error ? (
        <Banner text={error} tone="error" />
      ) : (
        <FlatList
          data={rows}
          keyExtractor={(s) => s.id}
          contentContainerStyle={{ gap: 10, paddingBottom: 42 }}
          ListEmptyComponent={
            <Text style={{ color: c.sec }}>{!rows ? "Loading…" : query ? "No matches" : "Use Settle in a thread to save it here."}</Text>
          }
          renderItem={({ item: s }) => (
            <View style={{ padding: 16, backgroundColor: c.card, borderRadius: 14, gap: 10 }}>
              <Text style={{ color: c.sec }}>
                {m.projects.find((p) => p.id === s.projectId)?.name ?? machine} · {ago(s.settledAt!)}
              </Text>
              <Text style={{ color: c.text, fontSize: 17, fontWeight: "600" }}>{s.title}</Text>
              {!!s.summaryPath && (
                <Button
                  label="Continue with summary"
                  kind="plain"
                  disabled={!m.projects.some((p) => p.id === s.projectId)}
                  onPress={() => router.push({ pathname: "/new", params: { machine, settled: s.id } })}
                />
              )}
            </View>
          )}
        />
      )}
    </View>
  );
}
