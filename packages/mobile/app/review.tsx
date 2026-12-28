import { useEffect, useState } from "react";
import { FlatList, Pressable, Text, TextInput, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import type { ForgeState } from "@saturn/protocol";
import { call, useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Choice, HeaderButton } from "../src/ui.tsx";

export default function Review() {
  const { machine } = useLocalSearchParams<{ machine: string }>();
  const online = useStore((s) => s.machines[machine]?.conn === "open");
  const c = useColors();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("all");
  const [data, setData] = useState<ForgeState>();
  const [error, setError] = useState("");
  const [refresh, setRefresh] = useState(0);
  useEffect(() => {
    if (!online) return;
    let stopped = false,
      timer: ReturnType<typeof setTimeout>;
    async function load(force = false) {
      try {
        const state = await call(machine, "forge.get", { refresh: force });
        if (stopped) return;
        setData(state);
        setError("");
        if (state.loading) timer = setTimeout(() => void load(), 1500);
      } catch (e) {
        if (!stopped) setError(String(e));
      }
    }
    void load(refresh > 0);
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [online, machine, refresh]);
  const items = (data?.items ?? []).filter(
    (i) =>
      i.kind !== "issue" &&
      (filter === "all" || i.kind === filter) &&
      [i.title, i.author, i.repo, "#" + i.number, i.branch].join(" ").toLowerCase().includes(query.trim().toLowerCase()),
  );
  return (
    <View style={{ flex: 1, paddingHorizontal: 14, gap: 12 }}>
      <Stack.Screen
        options={{
          title: "Code review",
          headerRight: () => <HeaderButton label="Refresh" disabled={!online || data?.loading} onPress={() => setRefresh((x) => x + 1)} />,
        }}
      />
      {!online ? <Banner tone="info" text="Reconnect to load pull requests." /> : error ? <Banner tone="error" text={error} /> : null}
      {data?.accounts.map((a) => (a.error ? <Banner key={a.id} tone="error" text={a.host + " · " + a.error} /> : null))}
      <TextInput
        value={query}
        onChangeText={setQuery}
        placeholder="Search pull requests"
        placeholderTextColor={c.ter}
        style={{ padding: 13, backgroundColor: c.card, borderRadius: 12, color: c.text, fontSize: 16 }}
      />
      <Choice
        value={filter}
        onChange={setFilter}
        options={[
          { value: "all", label: "All" },
          { value: "review", label: "Needs review" },
          { value: "pr", label: "My PRs" },
        ]}
      />
      <FlatList
        data={items}
        keyExtractor={(i) => [i.forge, i.repo, i.number, i.kind].join("/")}
        contentContainerStyle={{ gap: 10, paddingBottom: 40 }}
        refreshing={!!data?.loading}
        onRefresh={() => setRefresh((x) => x + 1)}
        ListEmptyComponent={
          <Text style={{ color: c.sec }}>
            {!online || error
              ? ""
              : !data || data.loading
                ? "Loading…"
                : !data.accounts.length
                  ? "Connect GitHub or Forgejo on this machine in desktop settings."
                  : "No matching pull requests."}
          </Text>
        }
        renderItem={({ item: i }) => (
          <Pressable
            disabled={!online}
            style={{ gap: 8, padding: 15, borderRadius: 14, backgroundColor: c.card }}
            onPress={() =>
              router.push({
                pathname: "/pull",
                params: {
                  machine,
                  forge: i.forge,
                  repo: i.repo,
                  number: String(i.number),
                  title: i.title,
                  author: i.author ?? "",
                  base: i.base ?? "",
                  branch: i.branch ?? "",
                  user: data?.accounts.find((a) => a.id === i.forge)?.user ?? "",
                  draft: i.draft ? "yes" : "no",
                },
              })
            }
          >
            <Text style={{ color: c.sec }}>
              {i.repo} #{i.number}
              {i.draft ? " · Draft" : ""}
            </Text>
            <Text style={{ color: c.text, fontWeight: "600", fontSize: 17 }}>{i.title}</Text>
            <Text style={{ color: c.sec }}>
              {i.author} · {i.kind === "review" ? "Review requested" : (i.review ?? "Open")}
            </Text>
            <Text style={{ color: i.ci === "failure" ? c.red : i.ci === "success" ? c.green : c.sec }}>
              CI · {i.ci ?? "Unknown"} {i.additions !== null && <Text style={{ color: c.green }}>+{i.additions}</Text>}{" "}
              {i.deletions !== null && <Text style={{ color: c.red }}>−{i.deletions}</Text>}
            </Text>
          </Pressable>
        )}
      />
    </View>
  );
}
