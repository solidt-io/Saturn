import { useEffect, useMemo, useState } from "react";
import { Alert, ScrollView, Text, View } from "react-native";
import { useIsFocused } from "expo-router/react-navigation";
import type { Design, Result } from "@saturn/protocol";
import { resolveProposal } from "@saturn/protocol/design";
import { preview } from "@saturn/protocol/preview";
import { DesignSurface } from "./DesignSurface.tsx";
import { Button, Banner } from "./ui.tsx";
import { useColors } from "./theme.ts";
import { call, useStore } from "./store.ts";

type Item = { proposal: number; revision?: never } | { revision: number; proposal?: never };
type Selection = { item: Item; doc: Design; conflict: boolean; version: number };

export function DesignReview({
  machine,
  projectId,
  live,
  onPublished,
}: {
  machine: string;
  projectId: string;
  live: Design;
  onPublished: (doc: Design) => void;
}) {
  const c = useColors();
  const focused = useIsFocused();
  const remote = useStore((s) => s.machines[machine]);
  const [proposals, setProposals] = useState<Result<"design.proposals">>([]);
  const [history, setHistory] = useState<number[]>([]);
  const [selection, setSelection] = useState<Selection>();
  const [size, setSize] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  const doc = selection?.doc;
  const source = useMemo(() => (doc?.html ? preview(doc.html, doc.css).source : ""), [doc]);
  const online = remote?.conn === "open";
  useEffect(() => {
    if (!online || !focused || selection) return;
    let active = true;
    setError("");
    Promise.all([call(machine, "design.proposals", { projectId }), call(machine, "design.history", { projectId })]).then(
      ([list, versions]) => {
        if (!active) return;
        setProposals(list);
        setHistory(versions);
      },
      (e) => {
        if (active) setError(String(e));
      },
    );
    return () => {
      active = false;
    };
  }, [machine, projectId, live.version, online, focused, reload, selection]);
  async function inspect(item: Item) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const candidate =
        item.proposal !== undefined
          ? await call(machine, "design.preview", { projectId, proposal: item.proposal })
          : await call(machine, "design.read", { projectId, revision: item.revision });
      if (!candidate) throw new Error("Revision unavailable");
      const merged =
        item.proposal !== undefined
          ? await resolveProposal(candidate, live, (revision) => call(machine, "design.read", { projectId, revision }).catch(() => null))
          : candidate;
      setSelection({ item, doc: merged ?? candidate, conflict: !merged, version: live.version });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function apply(review: Selection, publish: boolean) {
    setBusy(true);
    setError("");
    try {
      const proposal = review.item.proposal;
      if (publish) {
        const saved = await call(machine, "design.save", { projectId, ...review.doc, version: review.version, proposal });
        onPublished(saved);
      } else if (proposal !== undefined) {
        await call(machine, "design.dismiss", { projectId, proposal });
        setSelection(undefined);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  function confirm(review: Selection, publish: boolean) {
    const action = publish ? "Publish" : "Dismiss";
    Alert.alert(
      action + (review.item.proposal !== undefined ? " proposal #" + review.item.proposal + "?" : " revision " + review.item.revision + "?"),
      publish ? "This saves a new shared revision with the displayed design, purposes and sketch." : "This removes the proposal from this project.",
      [
        { text: "Cancel", style: "cancel" },
        { text: action, style: publish ? "default" : "destructive", onPress: () => void apply(review, publish) },
      ],
    );
  }
  const heading = { fontSize: 18, fontWeight: "600" as const, color: c.text };
  return (
    <ScrollView style={{ width: "100%" }} contentContainerStyle={{ gap: 12, paddingBottom: 48 }}>
      {!online && <Banner tone="info" text="Machine offline" />}
      {!!error && <Banner tone="error" text={error} />}
      {selection && doc ? (
        <>
          <Button
            kind="plain"
            label="Back to list"
            disabled={busy}
            onPress={() => {
              setSelection(undefined);
              setError("");
            }}
          />
          <Text style={heading}>
            {selection.item.proposal !== undefined ? "Proposal #" + selection.item.proposal : "Revision " + selection.item.revision}
          </Text>
          <View
            onLayout={(e) => setSize(e.nativeEvent.layout.width)}
            pointerEvents="none"
            style={{ width: "100%", aspectRatio: 1.5, backgroundColor: "white", overflow: "hidden" }}
          >
            {!!size && <DesignSurface size={size} html={source} strokes={doc.strokes} />}
          </View>
          {selection.version !== live.version ? (
            <Banner text="Design changed. Reopen this preview before publishing." tone="info" />
          ) : (
            selection.conflict && (
              <Banner text="Unable to merge this proposal. Ask the agent to read the current revision and propose again." tone="error" />
            )
          )}
          <Button
            label="Publish as new revision"
            disabled={!online || selection.conflict || busy || selection.version !== live.version}
            onPress={() => confirm(selection, true)}
          />
          {selection.item.proposal !== undefined && (
            <Button kind="danger" label="Dismiss proposal" disabled={!online || busy} onPress={() => confirm(selection, false)} />
          )}
          {Object.entries(doc.purposes).map(([id, text]) => (
            <Text selectable key={id} style={{ color: c.text }}>
              #{id} · {text}
            </Text>
          ))}
          <Text style={heading}>HTML</Text>
          <Text selectable style={{ color: c.sec }}>
            {doc.html || "—"}
          </Text>
          <Text style={heading}>CSS</Text>
          <Text selectable style={{ color: c.sec }}>
            {doc.css || "—"}
          </Text>
        </>
      ) : (
        <>
          <Button kind="plain" label="Refresh" disabled={!online || busy} onPress={() => setReload((n) => n + 1)} />
          <Text style={heading}>Proposals ({proposals.length})</Text>
          {proposals.map((p) => (
            <Button
              kind="plain"
              key={p.id}
              disabled={busy || !online}
              label={"#" + p.id + " · " + (remote?.sessions[p.session]?.title ?? p.session) + " · revision " + p.version}
              onPress={() => void inspect({ proposal: p.id })}
            />
          ))}
          <Text style={heading}>History ({history.length})</Text>
          {history.map((revision) => (
            <Button
              kind="plain"
              key={revision}
              disabled={busy || !online}
              label={"Revision " + revision}
              onPress={() => void inspect({ revision })}
            />
          ))}
        </>
      )}
    </ScrollView>
  );
}
