import { useMemo, useState } from "react";
import { Pressable, RefreshControl, SectionList, StyleSheet, Text, View } from "react-native";
import { Stack, router } from "expo-router";
import { ago } from "@saturn/protocol/format";
import type { Session } from "@saturn/protocol";
import { reload, useStore } from "../src/store.ts";
import type { Machine } from "../src/store.ts";
import { describe, toneColor, toneLabel, toneOf } from "../src/status.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button, HeaderButton } from "../src/ui.tsx";

interface Row {
  machine: string;
  session: Session;
}

interface Section {
  key: string;
  title: string;
  data: Row[];
}

/** Sessions by project, the one with the latest activity first; tasks an agent started show in their parent's chat. */
function sections(machines: Record<string, Machine>): Section[] {
  const many = Object.keys(machines).length > 1;
  const out: (Section & { at: number })[] = [];
  for (const [name, m] of Object.entries(machines)) {
    const byProject = new Map<string, Row[]>();
    for (const s of Object.values(m.sessions)) {
      if (s.parentId || s.archived) continue;
      byProject.set(s.projectId, [...(byProject.get(s.projectId) ?? []), { machine: name, session: s }]);
    }
    for (const [pid, rows] of byProject) {
      rows.sort((a, b) => b.session.lastActivity - a.session.lastActivity);
      const project = m.projects.find((p) => p.id === pid)?.name ?? "Other";
      out.push({ key: `${name}/${pid}`, title: many ? `${project} · ${name}` : project, data: rows, at: rows[0].session.lastActivity });
    }
  }
  return out.sort((a, b) => b.at - a.at);
}

export default function Sessions() {
  const c = useColors();
  const machines = useStore((s) => s.machines);
  const loaded = useStore((s) => s.loaded);
  const [refreshing, setRefreshing] = useState(false);
  const list = useMemo(() => sections(machines), [machines]);
  const down = Object.values(machines).filter((m) => m.conn !== "open");

  if (loaded && !Object.keys(machines).length) {
    return (
      <View style={[st.empty, { backgroundColor: c.bg }]}>
        <Stack.Screen options={{ title: "Saturn" }} />
        <Text style={[st.emptyTitle, { color: c.text }]}>Pair a machine</Text>
        <Text style={[st.emptyText, { color: c.sec }]}>
          Open Settings › Phone in Saturn on your computer, or run <Text style={{ fontWeight: "600" }}>saturn pair</Text> on the machine that runs saturnd, and
          scan the code it shows.
        </Text>
        <Button label="Scan the code" onPress={() => router.push("/pair")} />
      </View>
    );
  }

  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen
        options={{
          title: "Sessions",
          headerLeft: () => <HeaderButton label="Machines" onPress={() => router.push("/machines")} />,
          headerRight: () => <HeaderButton label="New" onPress={() => router.push("/new")} disabled={!Object.values(machines).some((m) => m.conn === "open")} />,
        }}
      />
      {down.map((m) => (
        <Banner key={m.pairing.name} tone={m.error ? "error" : "info"} text={m.conn === "connecting" ? `Connecting to ${m.pairing.name}…` : `${m.pairing.name} is offline${m.error ? `: ${m.error}` : ""}`} />
      ))}
      <SectionList
        sections={list}
        keyExtractor={(r) => `${r.machine}/${r.session.id}`}
        stickySectionHeadersEnabled={false}
        contentInsetAdjustmentBehavior="automatic"
        refreshControl={
          <RefreshControl
            refreshing={refreshing}
            onRefresh={() => {
              setRefreshing(true);
              void reload().finally(() => setRefreshing(false));
            }}
          />
        }
        renderSectionHeader={({ section }) => <Text style={[st.section, { color: c.sec }]}>{section.title}</Text>}
        renderItem={({ item }) => <SessionRow row={item} />}
        ListEmptyComponent={
          Object.values(machines).some((m) => m.conn === "open") ? (
            <Text style={[st.emptyText, { color: c.sec, padding: 32 }]}>No sessions yet. Start one with New.</Text>
          ) : undefined
        }
      />
    </View>
  );
}

function SessionRow({ row }: { row: Row }) {
  const c = useColors();
  const live = useStore((s) => s.machines[row.machine]?.live[row.session.id]);
  const t = toneOf(row.session, live);
  const s = row.session;
  return (
    <Pressable
      onPress={() => router.push({ pathname: "/session/[machine]/[id]", params: { machine: row.machine, id: s.id } })}
      style={({ pressed }) => [st.row, { backgroundColor: pressed ? c.fill : c.bg, borderBottomColor: c.sep }]}
      accessibilityRole="button"
      accessibilityLabel={`${s.title}, ${toneLabel[t]}, ${ago(s.lastActivity)}`}
    >
      <View style={[st.dot, { backgroundColor: toneColor(t, c) }]} />
      <View style={{ flex: 1, gap: 2 }}>
        <View style={{ flexDirection: "row", gap: 8, alignItems: "baseline" }}>
          <Text numberOfLines={1} style={[st.title, { color: c.text }]}>
            {s.title}
          </Text>
          <Text style={{ color: c.ter, fontSize: 13 }}>{ago(s.lastActivity)}</Text>
        </View>
        <Text numberOfLines={1} style={{ color: t === "waiting" ? c.orange : c.sec, fontSize: 14 }}>
          {t === "waiting" || t === "working" ? toneLabel[t] : [describe(s), s.branch].filter(Boolean).join(" · ")}
        </Text>
      </View>
    </Pressable>
  );
}

const st = StyleSheet.create({
  empty: { flex: 1, alignItems: "center", justifyContent: "center", padding: 32, gap: 14 },
  emptyTitle: { fontSize: 22, fontWeight: "700" },
  emptyText: { fontSize: 15, textAlign: "center", lineHeight: 21 },
  section: { fontSize: 13, fontWeight: "600", textTransform: "uppercase", letterSpacing: 0.4, paddingHorizontal: 16, paddingTop: 22, paddingBottom: 6 },
  row: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 16, paddingVertical: 12, borderBottomWidth: StyleSheet.hairlineWidth },
  dot: { width: 9, height: 9, borderRadius: 5 },
  title: { fontSize: 16, fontWeight: "500", flexShrink: 1 },
});
