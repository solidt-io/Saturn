import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, FlatList, Modal, useWindowDimensions, Pressable, ScrollView, Text, TextInput, View } from "react-native";
import { Stack, useLocalSearchParams } from "expo-router";
import type { HubBoard, HubIssue, HubComment, HubActivity } from "@saturn/protocol";
import { columns, stages, priorities, priorityLabel, matchingIssues, issueLabels, newIssue, type Priority } from "@saturn/protocol/issues";
import { call, useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button, Choice, HeaderButton, Label } from "../src/ui.tsx";

export default function Issues() {
  const { hub } = useLocalSearchParams<{ hub: string }>();
  const c = useColors();
  const online = useStore((s) => s.machines[hub]?.conn === "open");
  const [board, setBoard] = useState<HubBoard>();
  const { width } = useWindowDimensions();
  const [kanban, setKanban] = useState(false);
  const [filters, setFilters] = useState(false);
  const [label, setLabel] = useState("");
  const [person, setPerson] = useState("");
  const [priority, setPriority] = useState("");
  const [stage, setStage] = useState("all");
  const [search, setSearch] = useState("");
  const [draft, setDraft] = useState<HubIssue>();
  const [labels, setLabels] = useState("");
  const [activity, setActivity] = useState<HubActivity[]>([]);
  const [showActivity, setShowActivity] = useState(false);
  const [messages, setMessages] = useState<HubComment[]>([]);
  const [comment, setComment] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const current = useRef(0);
  const input = { backgroundColor: c.card, color: c.text, padding: 12, borderRadius: 12, fontSize: 16 };
  const rows = useMemo(
    () => matchingIssues(board?.issues ?? [], search, label, person, priority).filter((i) => kanban || stage === "all" || i.stage === stage),
    [board, search, stage, kanban, label, person, priority],
  );
  const original = board?.issues.find((i) => i.id === draft?.id);
  const changed =
    draft &&
    (JSON.stringify(draft) !== JSON.stringify(original ?? newIssue(draft.parent ?? undefined)) ||
      labels !== (original?.labels ?? []).join(", ") ||
      comment.trim());
  async function load(issue?: number, message?: string, save?: HubIssue) {
    const seq = ++current.current;
    setBusy(true);
    setError("");
    try {
      const result = await call(
        hub,
        "hub.issues",
        save
          ? { action: "save", issue: save }
          : issue
            ? message
              ? { action: "comment", issue, body: message }
              : { action: "thread", issue }
            : { action: "list" },
      );
      if (seq !== current.current) return;
      if (issue) {
        setActivity(result.activity ?? []);
        setMessages(result.comments ?? []);
        if (message) setComment("");
      } else {
        setBoard(result);
        if (save) setDraft(undefined);
      }
    } catch (e) {
      if (seq === current.current) setError(String(e));
    } finally {
      if (seq === current.current) setBusy(false);
    }
  }
  useEffect(() => {
    if (!online) setBusy(false);
    else if (!draft) void load();
    else if (draft.id) void load(draft.id);
    return () => {
      current.current++;
    };
  }, [online, hub]);
  function edit(i: HubIssue) {
    setDraft(i);
    setLabels(i.labels.join(", "));
    setShowActivity(false);
    setActivity([]);
    setMessages([]);
    setComment("");
    setError("");
    if (i.id) void load(i.id);
  }
  function close() {
    const discard = () => {
      setDraft(undefined);
      setError("");
      if (online) void load();
    };
    if (changed)
      Alert.alert("Discard draft?", "Unsaved edits and unposted comments will be lost.", [
        { text: "Keep editing", style: "cancel" },
        { text: "Discard", style: "destructive", onPress: discard },
      ]);
    else discard();
  }
  const header = (
    <Stack.Screen
      options={{
        title: draft ? (draft.id ? "SAT-" + draft.id : "New issue") : (board?.organization ?? "Shared tasks"),
        headerLeft: draft ? () => <HeaderButton label="Cancel" disabled={busy && online} onPress={close} /> : undefined,
        headerRight: () =>
          draft ? (
            <HeaderButton
              label="Save"
              bold
              disabled={!online || busy || !draft.title.trim() || !!comment.trim()}
              onPress={() => void load(undefined, undefined, { ...draft, labels: issueLabels(labels) })}
            />
          ) : (
            <HeaderButton label="New" bold disabled={!board || busy || !online} onPress={() => edit(newIssue())} />
          ),
        gestureEnabled: !draft,
      }}
    />
  );
  const notice = !online ? <Banner text="Offline. Reconnect to save changes." tone="info" /> : error ? <Banner text={error} tone="error" /> : null;
  const renderItem = ({ item }: { item: HubIssue }) => (
    <Pressable
      accessibilityRole="button"
      disabled={busy || !online}
      onPress={() => edit(item)}
      style={{ backgroundColor: c.card, borderRadius: 14, padding: 14, gap: 7 }}
    >
      <Text style={{ color: c.sec }}>
        SAT-{item.id} · {stages[item.stage]} · {priorityLabel(item.priority ?? "none")}
      </Text>
      <Text style={{ color: c.text, fontSize: 17, fontWeight: "600" }}>{item.title}</Text>
      <Text style={{ color: c.sec }}>{[item.assignee || "Unassigned", ...item.labels].join(" · ")}</Text>
    </Pressable>
  );
  const nFilters = [label, person, priority, !kanban && stage !== "all"].filter(Boolean).length;
  if (!draft)
    return (
      <View style={{ flex: 1 }}>
        {header}
        {notice}
        <View style={{ padding: 14, gap: 12 }}>
          <TextInput
            accessibilityLabel="Search issues"
            placeholder="Search title, label or SAT-…"
            placeholderTextColor={c.sec}
            style={input}
            value={search}
            onChangeText={setSearch}
          />
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 6 }}>
            <Choice
              value={kanban ? "board" : "list"}
              onChange={(v) => setKanban(v === "board")}
              options={[
                { value: "list", label: "List" },
                { value: "board", label: "Board" },
              ]}
            />
            <HeaderButton label={"Filters" + (nFilters ? " (" + nFilters + ")" : "")} onPress={() => setFilters(true)} />
          </View>
        </View>
        <Modal visible={filters} animationType="slide" presentationStyle="pageSheet" onRequestClose={() => setFilters(false)}>
          <View style={{ flex: 1, paddingTop: 30, backgroundColor: c.bg }}>
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 16 }}>
              <HeaderButton
                label="Clear"
                onPress={() => {
                  setStage("all");
                  setPerson("");
                  setPriority("");
                  setLabel("");
                }}
              />
              <Text style={{ color: c.text, fontSize: 18, fontWeight: "600" }}>Filters</Text>
              <HeaderButton label={"Show " + rows.length} onPress={() => setFilters(false)} />
            </View>
            <ScrollView contentContainerStyle={{ padding: 16, gap: 12, paddingBottom: 64 }}>
              {!kanban && (
                <>
                  <Label text="Status" />
                  <Choice
                    value={stage}
                    onChange={setStage}
                    options={[{ value: "all", label: "All" }, ...columns.map((value) => ({ value, label: stages[value] }))]}
                  />
                </>
              )}
              <Label text="Priority" />
              <Choice
                value={priority}
                onChange={setPriority}
                options={[{ value: "", label: "All" }, ...priorities.map((value) => ({ value, label: priorityLabel(value) }))]}
              />
              <Label text="Assignee" />
              <Choice
                value={person}
                onChange={setPerson}
                options={[
                  { value: "", label: "All" },
                  { value: "-", label: "Unassigned" },
                  ...(board?.members ?? []).map((name) => ({ value: "@" + name, label: name })),
                ]}
              />
              <Label text="Label" />
              <Choice
                value={label}
                onChange={setLabel}
                options={[
                  { value: "", label: "All" },
                  ...[...new Set(board?.issues.flatMap((i) => i.labels))].sort().map((value) => ({ value, label: value })),
                ]}
              />
            </ScrollView>
          </View>
        </Modal>
        {kanban && board ? (
          <ScrollView
            horizontal
            snapToInterval={Math.min(width - 44, 340) + 12}
            decelerationRate="fast"
            contentContainerStyle={{ paddingHorizontal: 14, gap: 12 }}
          >
            {columns.map((column) => {
              const tickets = rows.filter((i) => i.stage === column);
              return (
                <View key={column} style={{ width: Math.min(width - 44, 340), gap: 10 }}>
                  <Text style={{ color: c.text, fontSize: 17, fontWeight: "600" }}>
                    {stages[column]} · {tickets.length}
                  </Text>
                  <FlatList
                    data={tickets}
                    nestedScrollEnabled
                    keyExtractor={(item) => String(item.id)}
                    contentContainerStyle={{ gap: 10, paddingBottom: 60, flexGrow: 1 }}
                    refreshing={busy}
                    onRefresh={() => void load()}
                    renderItem={renderItem}
                    ListEmptyComponent={<Text style={{ color: c.sec }}>No matching issues</Text>}
                  />
                </View>
              );
            })}
          </ScrollView>
        ) : (
          <FlatList
            data={rows}
            keyExtractor={(i) => String(i.id)}
            contentContainerStyle={{ paddingHorizontal: 14, gap: 10, paddingBottom: 60 }}
            refreshing={busy}
            onRefresh={() => void load()}
            ListEmptyComponent={
              <Text style={{ color: c.sec }}>
                {busy ? "Loading…" : board ? "No matching issues." : "Enable hosting or join a Hub in desktop settings."}
              </Text>
            }
            renderItem={renderItem}
          />
        )}
      </View>
    );
  return (
    <ScrollView
      automaticallyAdjustKeyboardInsets
      keyboardShouldPersistTaps="handled"
      contentContainerStyle={{ padding: 16, paddingBottom: 80, gap: 6 }}
    >
      {header}
      {notice}
      <View pointerEvents={busy ? "none" : "auto"}>
        {draft.parent && <Text style={{ color: c.sec }}>Part of SAT-{draft.parent}</Text>}
        <Label text="Title" />
        <TextInput
          style={input}
          accessibilityLabel="Title"
          editable={!busy}
          value={draft.title}
          onChangeText={(title) => setDraft({ ...draft, title })}
        />
        <Label text="Description" />
        <TextInput
          style={[input, { minHeight: 100, textAlignVertical: "top" }]}
          multiline
          editable={!busy}
          accessibilityLabel="Description"
          value={draft.body}
          onChangeText={(body) => setDraft({ ...draft, body })}
        />
        <Label text="Status" />
        <Choice<HubIssue["stage"]>
          value={draft.stage}
          options={columns.map((value) => ({ value, label: stages[value] }))}
          onChange={(value) => setDraft({ ...draft, stage: value })}
        />
        <Label text="Priority" />
        <Choice<Priority>
          value={draft.priority ?? "none"}
          options={priorities.map((value) => ({ value, label: priorityLabel(value) }))}
          onChange={(priority) => setDraft({ ...draft, priority })}
        />
        <Label text="Assignee" />
        <Choice
          value={draft.assignee}
          options={[{ value: "", label: "Unassigned" }, ...(board?.members ?? []).map((value) => ({ value, label: value }))]}
          onChange={(assignee) => setDraft({ ...draft, assignee })}
        />
        <Label text="Labels, separated by commas" />
        <TextInput style={input} editable={!busy} accessibilityLabel="Labels" value={labels} onChangeText={setLabels} />
      </View>
      {draft.id > 0 && (
        <>
          <Button kind="plain" label="Add sub-issue" disabled={busy || !!changed} onPress={() => edit(newIssue(draft.id))} />
          {!!activity.length && (
            <Button
              kind="plain"
              label={showActivity ? "Hide activity" : "Activity (" + activity.length + ")"}
              onPress={() => setShowActivity((v) => !v)}
            />
          )}
          {showActivity &&
            activity.map((a) => (
              <View key={a.version} style={{ padding: 10, gap: 5 }}>
                <Text style={{ color: c.sec }}>
                  {a.author === null ? "Hub owner" : "@" + a.author} · {new Date(a.created).toLocaleString()} · v{a.version}
                </Text>
                <Text style={{ color: c.text }}>{a.summary}</Text>
              </View>
            ))}
          <Label text="Discussion" />
          {messages.map((m) => (
            <View key={m.id} style={{ padding: 12, borderRadius: 12, backgroundColor: c.card, gap: 6 }}>
              <Text style={{ color: c.sec }}>
                {m.author === null ? "Hub owner" : "@" + m.author} · {new Date(m.created).toLocaleString()}
              </Text>
              <Text selectable style={{ color: c.text }}>
                {m.body}
              </Text>
            </View>
          ))}
          <TextInput
            style={input}
            accessibilityLabel="Comment"
            multiline
            value={comment}
            editable={!busy}
            placeholder="Write a comment…"
            placeholderTextColor={c.sec}
            onChangeText={setComment}
          />
          <Button label="Post comment" disabled={!online || busy || !comment.trim()} onPress={() => void load(draft.id, comment.trim())} />
          <Button kind="plain" label="Refresh comments" disabled={!online || busy} onPress={() => void load(draft.id)} />
        </>
      )}
    </ScrollView>
  );
}
