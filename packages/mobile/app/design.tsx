import { useMemo, useEffect, useRef, useState } from "react";
import { ScrollView, TextInput, Text, View, type GestureResponderEvent, useWindowDimensions } from "react-native";
import { Stack, router, useLocalSearchParams, useNavigation } from "expo-router";
import { useIsFocused } from "expo-router/react-navigation";
import { DesignSurface } from "../src/DesignSurface.tsx";
import { DesignReview } from "../src/DesignReview.tsx";
import { preview } from "@saturn/protocol/preview";

import type { Design } from "@saturn/protocol";
import { call, useStore } from "../src/store.ts";
import { Button, Banner, Choice } from "../src/ui.tsx";
import { useColors } from "../src/theme.ts";

type Point = [number, number];
const drafts = new Map<string, Point[][]>();

export default function Sketch() {
  const { machine, projectId } = useLocalSearchParams<{ machine: string; projectId: string }>();
  const id = JSON.stringify([machine, projectId]);
  const c = useColors();
  const focused = useIsFocused();
  const navigation = useNavigation();
  const project = useStore((s) => s.machines[machine]?.projects.find((p) => p.id === projectId)?.name);
  const machineState = useStore((s) => s.machines[machine]);
  const chats = Object.values(machineState?.sessions ?? {}).filter(
    (s) => s.projectId === projectId && !s.parentId && !s.archived && s.view === "chat",
  );
  const [mode, setMode] = useState<"Sketch" | "Purpose" | "Agent" | "Review">("Sketch");
  const [note, setNote] = useState<{ key: string; text: string; original: string }>();
  const [element, setElement] = useState("");
  const [doc, setDoc] = useState<Design>();
  const output = useMemo(() => preview(doc?.html ?? "", doc?.css ?? "", note?.key), [doc?.html, doc?.css, note?.key]);

  const [pending, setPending] = useState<Point[][]>(() => drafts.get(id) ?? []);
  const line = useRef<Point[]>([]);
  const [points, setPoints] = useState<Point[]>([]);
  const [busy, setBusy] = useState(false);
  const [readError, setReadError] = useState("");
  const [error, setError] = useState("");
  const { width, height } = useWindowDimensions();
  const size = Math.max(1, Math.min(width - 32, (height - 286) * 1.5));
  function edit(next: Point[][]) {
    if (next.length) drafts.set(id, next);
    else drafts.delete(id);
    setPending(next);
  }
  useEffect(() => {
    if (!focused || busy) return;
    let version = doc?.version;
    let active = true,
      loading = false;
    async function load() {
      if (loading) return;
      loading = true;
      try {
        const next = await call(machine, "design.read", { projectId, version });
        if (!active) return;
        setReadError("");
        if (next) {
          version = next.version;
          setDoc(current => current && current.version > next.version ? current : next);
        }
      } catch (e) {
        if (active) setReadError(String(e));
      } finally {
        loading = false;
      }
    }
    void load();
    const timer = setInterval(load, 3000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [focused, busy, machine, projectId]);
  function point(e: GestureResponderEvent): Point {
    return [
      Math.max(0, Math.min(1200, Math.round((e.nativeEvent.locationX * 1200) / size))),
      Math.max(0, Math.min(800, Math.round((e.nativeEvent.locationY * 1200) / size))),
    ];
  }
  async function publish() {
    if (!doc || busy || !pending.length) return;
    setBusy(true);
    setError("");
    try {
      const saved = await call(machine, "design.save", { projectId, version: doc.version, strokes: [...doc.strokes, ...pending] });
      setDoc(saved);
      edit([]);
      return saved;
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  function purpose(key: string) {
    return doc && Object.hasOwn(doc.purposes, key) ? doc.purposes[key] : "";
  }
  function begin(key: string) {
    if (!doc || !key || busy || note) return;
    setError("");
    setNote({ key, text: purpose(key), original: purpose(key) });
  }
  async function saveNote() {
    if (!doc || busy || !note || note.original !== purpose(note.key)) return;
    const purposes = { ...doc.purposes, [note.key]: note.text };
    if (!note.text.trim()) delete purposes[note.key];
    setBusy(true);
    setError("");
    try {
      setDoc(await call(machine, "design.save", { projectId, version: doc.version, purposes }));
      setNote(undefined);
      setElement("");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  const inputStyle = { color: c.text, backgroundColor: c.card, fontSize: 16, padding: 12, borderRadius: 12 };
  return (
    <View style={{ flex: 1, padding: 16, alignItems: "center", gap: 12, backgroundColor: c.bg }}>
      <Stack.Screen options={{ title: project ?? "Sketch" }} />
      <Text style={{ color: c.sec }}>
        {machine} · {doc ? "Revision " + doc.version : "Loading…"}
      </Text>
      <Choice<"Sketch" | "Purpose" | "Agent" | "Review">
        options={[
          { value: "Sketch", label: "Sketch" },
          { value: "Purpose", label: "Purpose" },
          { value: "Agent", label: "Agent" },
          { value: "Review", label: "Review" },
        ]}
        value={mode}
        onChange={(v) => {
          if (!busy) {
            setMode(v);
            setError("");
          }
        }}
      />
      {!!(error || readError) && <Banner tone="error" text={error || readError} />}
      {mode === "Review" ? (
        pending.length || note ? (
          <Banner text="Share pending strokes and finish editing purposes before reviewing changes." tone="info" />
        ) : (
          doc && (
            <DesignReview
              machine={machine}
              projectId={projectId}
              live={doc}
              onPublished={(next) => {
                setDoc(current => current && current.version > next.version ? current : next);
                setMode("Sketch");
              }}
            />
          )
        )
      ) : mode === "Agent" ? (
        <ScrollView style={{ width: "100%" }} contentContainerStyle={{ gap: 12, paddingBottom: 48 }}>
          <Text style={{ color: c.sec }}>
            {note
              ? "Finish editing the purpose before choosing a chat."
              : !chats.length
                ? "Open a chat in this project first."
                : pending.length
                  ? "Choose a chat to share your strokes and prepare a request for review. You can edit the message before sending."
                  : "Choose a chat to prepare a request for a design proposal. Review the message before sending."}
          </Text>
          {chats.map((s) => (
            <Button
              key={s.id}
              kind="plain"
              label={s.title || s.agent || "Chat"}
              disabled={busy || !!note || machineState?.conn !== "open" || !doc || (!doc.version && !pending.length)}
              onPress={async () => {
                const current = pending.length ? await publish() : doc;
                if (!current?.version || !navigation.isFocused()) return;
                router.push({ pathname: "/session/[machine]/[id]", params: { machine, id: s.id, designRevision: String(current.version) } });
              }}
            />
          ))}
        </ScrollView>
      ) : mode === "Purpose" ? (
        <ScrollView
          style={{ width: "100%" }}
          contentContainerStyle={{ gap: 12, paddingBottom: 64 }}
          keyboardShouldPersistTaps="handled"
          automaticallyAdjustKeyboardInsets
        >
          {note ? (
            <>
              <Text style={{ color: c.text, fontWeight: "600" }}>#{note.key}</Text>
              {output.ids.includes(note.key) ? (
                <View style={{ width: size, height: (size * 2) / 3, backgroundColor: "white", borderRadius: 8, overflow: "hidden" }}>
                  <DesignSurface size={size} html={output.source} strokes={[]} />
                </View>
              ) : (
                <Banner tone="info" text="No element in this preview has that id." />
              )}
              {output.duplicates.has(note.key) && <Banner tone="info" text="Several elements share this id and purpose." />}
              <TextInput
                multiline
                editable={!busy}
                accessibilityLabel="Element purpose"
                style={[inputStyle, { minHeight: 110, textAlignVertical: "top" }]}
                value={note.text}
                onChangeText={(text) => setNote({ ...note, text })}
                placeholder="What should this element do?"
                placeholderTextColor={c.sec}
              />
              {note.original !== purpose(note.key) && (
                <>
                  <Banner tone="info" text={"This purpose changed on another device. Latest saved text — " + (purpose(note.key) || "(removed)")} />
                  <Button label="Keep my draft and review" kind="plain" onPress={() => setNote({ ...note, original: purpose(note.key) })} />
                </>
              )}
              <Button
                label={note.text.trim() ? "Save purpose" : "Remove purpose"}
                busy={busy}
                disabled={note.original !== purpose(note.key) || note.text === note.original || (!note.original && !note.text.trim())}
                onPress={() => void saveNote()}
              />
              <Button
                label="Cancel"
                kind="plain"
                disabled={busy}
                onPress={() => {
                  setNote(undefined);
                  setError("");
                }}
              />
            </>
          ) : (
            <>
              <Text style={{ color: c.sec }}>Enter an HTML id or choose a saved purpose.</Text>
              <TextInput
                accessibilityLabel="Element id"
                autoCorrect={false}
                autoCapitalize="none"
                style={inputStyle}
                placeholder="save-button"
                placeholderTextColor={c.sec}
                value={element}
                onChangeText={setElement}
              />
              <Button label="Edit purpose" disabled={!doc || !element.trim()} onPress={() => begin(element.trim())} />
              {[...new Set([...output.ids, ...Object.keys(doc?.purposes ?? {})])].map((key) => (
                <View key={key} style={{ gap: 6 }}>
                  <Button label={"#" + key + (!output.ids.includes(key) ? " (missing)" : output.duplicates.has(key) ? " (duplicate id)" : "")} kind="plain" onPress={() => begin(key)} />
                  <Text style={{ color: c.text }}>{purpose(key) || "Add purpose"}</Text>
                </View>
              ))}
            </>
          )}
        </ScrollView>
      ) : (
        <>
          <View
            accessibilityLabel="Project sketch"
            style={{ width: size, height: (size * 2) / 3, backgroundColor: "white", borderRadius: 8, overflow: "hidden" }}
            onStartShouldSetResponder={() => !!doc && !busy}
            onResponderGrant={(e) => {
              line.current = [point(e)];
              setPoints(line.current);
            }}
            onResponderMove={(e) => {
              const p = point(e),
                last = line.current.at(-1);
              if (last && Math.hypot(p[0] - last[0], p[1] - last[1]) >= 2) {
                line.current.push(p);
                setPoints([...line.current]);
              }
            }}
            onResponderRelease={(e) => {
              if (line.current.length) edit([...pending, [...line.current, point(e)]]);
              line.current = [];
              setPoints([]);
            }}
            onResponderTerminate={() => {
              line.current = [];
              setPoints([]);
            }}
          >
            <DesignSurface size={size} html={doc?.html ? output.source : ""} strokes={[...(doc?.strokes ?? []), ...pending, points]} />
          </View>
          <View style={{ flexDirection: "row", gap: 10 }}>
            <Button label="Undo" kind="plain" disabled={busy || !pending.length} onPress={() => edit(pending.slice(0, -1))} />
            <Button label="Share strokes" disabled={!pending.length || !doc} busy={busy} onPress={() => void publish()} />
          </View>
        </>
      )}
    </View>
  );
}
