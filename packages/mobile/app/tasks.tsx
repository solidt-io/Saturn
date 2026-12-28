import { useEffect, useRef, useState } from "react";
import { FlatList, Modal, Pressable, ScrollView, Text, TextInput, View, useWindowDimensions } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { BOARD_COLUMNS, type BoardStatus, type BoardTask } from "@saturn/protocol";
import { issueLabels } from "@saturn/protocol/issues";
import { call, useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button, Choice, HeaderButton, Label } from "../src/ui.tsx";

const names = {
  backlog: "Backlog",
  ready: "Ready",
  doing: "Doing",
  blocked: "Blocked",
  review: "Review",
  ci: "CI",
  mergeable: "Mergeable",
  done: "Done",
};
const priorities = ["urgent", "high", "medium", "low", ""];
const priorityIcon: Record<string, string> = { urgent: "!", high: "▂▄▆", medium: "▂▄", low: "▂" };
const options = (values: string[], empty: string) =>
  values.map((value) => ({ value, label: value ? value[0].toUpperCase() + value.slice(1) : empty }));
type Draft = {
  original?: BoardTask;
  project: string;
  title: string;
  status: BoardStatus;
  body: string;
  module: string;
  labels: string;
  priority: string;
  due: string;
  workType: string;
};

export default function Tasks() {
  const { machine } = useLocalSearchParams<{ machine: string }>();
  const m = useStore((s) => s.machines[machine]);
  const online = m?.conn === "open";
  const projects = m?.projects.filter((p) => p.id !== "wiki" && p.id !== "orchestrator") ?? [];
  const c = useColors();
  const { width } = useWindowDimensions();
  const [tasks, setTasks] = useState<BoardTask[]>([]);
  const [project, setProject] = useState("");
  const [area, setArea] = useState("");
  const [query, setQuery] = useState("");
  const [board, setBoard] = useState(true);
  const [create, setCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [draft, setDraft] = useState<Draft>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  const input = { color: c.text, backgroundColor: c.card, borderRadius: 12, padding: 12, fontSize: 16 };
  const scoped = tasks.filter((t) => !project || t.projectId === project);
  const areas = [...new Set(scoped.map((t) => t.module).filter((x): x is string => !!x))].sort();
  const visible = scoped.filter(
    (t) =>
      (!area || t.module === area) &&
      [t.ref, t.title, t.body, t.module, t.priority, ...(t.labels ?? [])].join(" ").toLowerCase().includes(query.trim().toLowerCase()),
  );
  function pick(id: string) {
    setProject(id);
    setArea("");
    setQuery("");
  }
  async function load() {
    if (!online) return;
    const id = ++seq.current;
    setLoading(true);
    try {
      const data = await call(machine, "board.list", {});
      if (seq.current === id) setTasks(data);
    } catch (e) {
      if (id === seq.current) setError(String(e));
    } finally {
      if (seq.current === id) setLoading(false);
    }
  }
  useEffect(() => {
    void load();
    return () => {
      seq.current++;
    };
  }, [machine, online, m?.boardRevision]);
  async function run(action: () => Promise<void>) {
    if (busy || !online) return;
    setBusy(true);
    setError("");
    try {
      await action();
      await load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  function edit(t?: BoardTask) {
    setError("");
    setDraft({
      original: t,
      project: t?.projectId || project || projects[0]?.id || "",
      title: t?.title ?? "",
      body: t?.body ?? "",
      status: t?.status ?? "backlog",
      module: t?.module ?? area,
      priority: t?.priority ?? "",
      labels: t?.labels?.join(", ") ?? "",
      due: t?.due ?? "",
      workType: t?.workType ?? "task",
    });
  }
  function change(p: Partial<Draft>) {
    setDraft((d) => d && { ...d, ...p });
  }
  function save(d: Draft) {
    void run(async () => {
      const { original, labels, ...fields } = d;
      const data = { ...fields, title: d.title.trim(), labels: issueLabels(labels) };
      if (original) {
        const fresh = await call(machine, "board.get", { ref: original.ref });
        if (fresh.updatedAt !== original.updatedAt || fresh.body !== original.body)
          throw Error("This task changed. Reopen it before saving.");
        const { project: _, ...patch } = data;
        await call(machine, "board.update", { ...patch, ref: original.ref });
      } else await call(machine, "board.create", data);
      setDraft(undefined);
    });
  }
  const notice = !online ? (
    <Banner tone="info" text="Offline. Reconnect to edit tasks." />
  ) : error ? (
    <Banner tone="error" text={error} />
  ) : null;
  const render = ({ item: t }: { item: BoardTask }) => (
    <Pressable
      accessibilityRole="button"
      onPress={() => edit(t)}
      style={({ pressed }) => ({ padding: 14, backgroundColor: c.card, borderRadius: 14, gap: 7, opacity: pressed ? 0.65 : 1 })}
    >
      <Text style={{ color: c.sec, fontSize: 12 }}>
        {t.ref} · {names[t.column]}
      </Text>
      <Text style={{ color: c.text, fontSize: 16, fontWeight: "600" }}>{t.title}</Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 9 }}>
        {!!t.priority && (
          <Text style={{ color: t.priority === "urgent" ? c.red : c.orange }}>
            {priorityIcon[t.priority]} {t.priority}
          </Text>
        )}
        {!!t.module && <Text style={{ color: c.acc }}>{t.module}</Text>}
        {!!t.labels?.length && <Text style={{ color: c.sec }}>{t.labels.join(" · ")}</Text>}
        {!!t.due && <Text style={{ color: c.sec }}>{t.due}</Text>}
        {!!t.subtasks.length && (
          <Text style={{ color: c.green }}>
            ✓ {t.subtasks.filter((s) => s.done).length}/{t.subtasks.length}
          </Text>
        )}
      </View>
      {t.pr && (
        <Text style={{ color: c.acc }}>
          PR #{t.pr.number} · {t.pr.title}
        </Text>
      )}
    </Pressable>
  );
  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen
        options={{
          title: "Tasks",
          headerRight: () => <HeaderButton label="New task" disabled={!online || busy || !projects.length} onPress={() => edit()} />,
        }}
      />
      <View style={{ padding: 14, gap: 10 }}>
        {notice}
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: 8, alignItems: "center" }}>
          <Choice
            value={project}
            onChange={pick}
            options={[{ value: "", label: "All projects" }, ...projects.map((p) => ({ value: p.id, label: p.name }))]}
          />
          <HeaderButton label="+ Project" disabled={!online} onPress={() => setCreate((v) => !v)} />
        </ScrollView>
        {create && (
          <View style={{ flexDirection: "row", gap: 8 }}>
            <TextInput
              autoFocus
              style={[input, { flex: 1 }]}
              placeholder="Project name"
              placeholderTextColor={c.ter}
              value={newName}
              onChangeText={setNewName}
            />
            <Button
              label="Create"
              busy={busy}
              disabled={!newName.trim() || !online}
              onPress={() =>
                void run(async () => {
                  const p = await call(machine, "projects.create", { name: newName.trim() });
                  pick(p.id);
                  setNewName("");
                  setCreate(false);
                })
              }
            />
          </View>
        )}
        <TextInput
          style={input}
          placeholder="Search tasks, labels and priority"
          placeholderTextColor={c.ter}
          value={query}
          onChangeText={setQuery}
        />
        {(areas.length > 0 || !!area) && (
          <ScrollView horizontal showsHorizontalScrollIndicator={false}>
            <Choice
              value={area}
              onChange={setArea}
              options={[{ value: "", label: "All areas" }, ...areas.map((value) => ({ value, label: value }))]}
            />
          </ScrollView>
        )}
        <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
          <Choice
            value={board ? "board" : "list"}
            options={[
              { value: "board", label: "Board" },
              { value: "list", label: "List" },
            ]}
            onChange={(v) => setBoard(v === "board")}
          />
          <HeaderButton
            label="Shared tasks"
            onPress={() => router.push({ pathname: "/issues", params: { hub: m?.via?.hub ?? machine } })}
          />
        </View>
      </View>
      {board ? (
        <ScrollView
          horizontal
          snapToInterval={Math.min(width - 44, 340) + 12}
          decelerationRate="fast"
          contentContainerStyle={{ paddingHorizontal: 14, gap: 12 }}
        >
          {BOARD_COLUMNS.map((col) => {
            const data = visible.filter((t) => t.column === col);
            return (
              <View key={col} style={{ width: Math.min(width - 44, 340) }}>
                <Text style={{ color: c.text, fontWeight: "600", fontSize: 16, marginBottom: 10 }}>
                  {names[col]} · {data.length}
                </Text>
                <FlatList
                  data={data}
                  renderItem={render}
                  keyExtractor={(t) => t.ref}
                  contentContainerStyle={{ gap: 10, paddingBottom: 40 }}
                  refreshing={loading}
                  onRefresh={load}
                  ListEmptyComponent={
                    <Text style={{ color: c.sec }}>{projects.length ? "No matching tasks" : "Create a project to get started."}</Text>
                  }
                />
              </View>
            );
          })}
        </ScrollView>
      ) : (
        <FlatList
          data={visible}
          keyExtractor={(t) => t.ref}
          renderItem={render}
          refreshing={loading}
          onRefresh={load}
          contentContainerStyle={{ paddingHorizontal: 14, gap: 10, paddingBottom: 40 }}
          ListEmptyComponent={<Text style={{ color: c.sec }}>No matching tasks</Text>}
        />
      )}
      <Modal
        visible={!!draft}
        presentationStyle="pageSheet"
        animationType="slide"
        onRequestClose={() => {
          if (!busy) setDraft(undefined);
        }}
      >
        {draft && (
          <ScrollView
            style={{ backgroundColor: c.bg }}
            contentContainerStyle={{ padding: 18, paddingTop: 36, paddingBottom: 65, gap: 9 }}
            automaticallyAdjustKeyboardInsets
            keyboardShouldPersistTaps="handled"
          >
            <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
              <HeaderButton label="Cancel" disabled={busy} onPress={() => setDraft(undefined)} />
              <Text style={{ color: c.text }}>{draft.original?.ref ?? "New task"}</Text>
              <HeaderButton
                bold
                label="Save"
                disabled={busy || !online || !draft.title.trim() || !draft.project}
                onPress={() => save(draft)}
              />
            </View>
            {notice}
            {!draft.original && (
              <Choice
                value={draft.project}
                options={projects.map((p) => ({ value: p.id, label: p.name }))}
                onChange={(project) => change({ project })}
              />
            )}
            <TextInput
              style={input}
              value={draft.title}
              placeholder="Title"
              placeholderTextColor={c.ter}
              onChangeText={(title) => change({ title })}
            />
            <Label text="Status" />
            <Choice
              value={draft.status}
              options={BOARD_COLUMNS.map((value) => ({ value, label: names[value] }))}
              onChange={(status) => change({ status })}
            />
            <Label text="Priority" />
            <Choice value={draft.priority} options={options(priorities, "None")} onChange={(priority) => change({ priority })} />
            <Label text="Type" />
            <Choice
              value={draft.workType}
              options={options(["task", "feature", "improvement", "bug"], "")}
              onChange={(workType) => change({ workType })}
            />
            <Label text="Area" />
            <TextInput style={input} value={draft.module} onChangeText={(module) => change({ module })} />
            <Label text="Labels" />
            <TextInput
              style={input}
              value={draft.labels}
              placeholder="Comma separated"
              placeholderTextColor={c.ter}
              onChangeText={(labels) => change({ labels })}
            />
            <Label text="Due date" />
            <TextInput
              style={input}
              value={draft.due}
              placeholder="YYYY-MM-DD"
              placeholderTextColor={c.ter}
              onChangeText={(due) => change({ due })}
            />
            <Label text="Description and checklist" />
            <TextInput
              multiline
              style={[input, { minHeight: 135, textAlignVertical: "top" }]}
              value={draft.body}
              onChangeText={(body) => change({ body })}
              placeholder="Markdown · - [ ] Subtask"
              placeholderTextColor={c.ter}
            />
            {draft.original?.pr && (
              <Button
                label={"Review PR #" + draft.original.pr.number}
                kind="plain"
                onPress={() => {
                  const pr = draft.original!.pr!;
                  setDraft(undefined);
                  router.push({
                    pathname: "/pull",
                    params: { machine, forge: pr.forge, repo: pr.repo, number: String(pr.number), title: pr.title },
                  });
                }}
              />
            )}
            {!!draft.original?.waitingOn.length && (
              <Text style={{ color: c.orange }}>Waiting on {draft.original.waitingOn.join(", ")}</Text>
            )}
          </ScrollView>
        )}
      </Modal>
    </View>
  );
}
