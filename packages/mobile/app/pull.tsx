import { useEffect, useMemo, useState } from "react";
import { Alert, FlatList, Pressable, ScrollView, Text, TextInput, View } from "react-native";
import { Stack, useLocalSearchParams } from "expo-router";
import { numberedLines, splitPatch, type PatchFile } from "@saturn/protocol/reviewDiff";
import type { ForgeDetail, ForgeReviewer } from "@saturn/protocol";
import { Markdown } from "../src/Markdown.tsx";
import { call, useStore } from "../src/store.ts";
import { mono, useColors } from "../src/theme.ts";
import { Banner, Button, Choice, HeaderButton, Label } from "../src/ui.tsx";

function Diff({ file }: { file: PatchFile }) {
  const c = useColors();
  const lines = useMemo(() => numberedLines(file), [file]);
  return (
    <FlatList
      data={lines}
      keyExtractor={(_, i) => String(i)}
      contentContainerStyle={{ paddingBottom: 42 }}
      ListHeaderComponent={
        <Text selectable style={{ color: c.text, padding: 12 }}>
          {file.kind} · {file.kind === "renamed" ? file.before + " → " : ""}
          {file.path}
          {file.binary ? " · Binary file" : ""}
        </Text>
      }
      renderItem={({ item: i }) => {
        const color = i.kind === "add" ? c.green : i.kind === "del" ? c.red : i.kind === "meta" ? c.acc : c.text;
        return (
          <View style={{ flexDirection: "row", backgroundColor: i.kind === "context" ? c.code : color + "16", paddingVertical: 2 }}>
            <Text style={{ width: 50, textAlign: "right", paddingRight: 8, fontFamily: mono, color: c.ter, fontSize: 12 }}>
              {i.line ?? i.old}
            </Text>
            <Text selectable style={{ flex: 1, color, fontFamily: mono, fontSize: 13 }}>
              {i.text}
            </Text>
          </View>
        );
      }}
    />
  );
}
const key = (r: ForgeReviewer) => (r.team ? "team:" : "user:") + r.login.toLowerCase();
export default function Pull() {
  const p = useLocalSearchParams<{
    machine: string;
    forge: string;
    repo: string;
    number: string;
    author?: string;
    title: string;
    branch?: string;
    base?: string;
    user?: string;
    draft?: string;
  }>();
  const { machine, forge, repo } = p;
  const online = useStore((s) => s.machines[machine]?.conn === "open");
  const ref = useMemo(() => ({ forge, repo, number: Number(p.number) }), [forge, repo, p.number]);
  const c = useColors();
  const [tab, setTab] = useState("Overview");
  const [detail, setDetail] = useState<ForgeDetail>();
  const [files, setFiles] = useState<PatchFile[]>();
  const [file, setFile] = useState<PatchFile>();
  const [people, setPeople] = useState<ForgeReviewer[]>([]);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [reload, setReload] = useState(0);
  useEffect(() => {
    if (!online) return;
    let stopped = false;
    setError("");
    setFile(undefined);
    setFiles(undefined);
    setDetail(undefined);
    const fail = (e: unknown) => {
      if (!stopped) setError(String(e));
    };
    void call(machine, "forge.detail", ref)
      .then((d) => {
        if (!stopped) setDetail(d);
      })
      .catch(fail);
    void call(machine, "forge.patch", ref)
      .then((s) => {
        if (!stopped) setFiles(splitPatch(s));
      })
      .catch(fail);
    return () => {
      stopped = true;
    };
  }, [machine, ref, reload, online]);
  useEffect(() => {
    if (!online || tab !== "Reviewers") return;
    let stopped = false;
    void call(machine, "forge.reviewerCandidates", ref)
      .then((r) => {
        if (!stopped) {
          setPeople(r.candidates);
          if (r.warnings.length) setError(r.warnings.join("\n"));
        }
      })
      .catch((e) => {
        if (!stopped) setError(String(e));
      });
    return () => {
      stopped = true;
    };
  }, [tab, machine, ref, online, reload]);
  function confirm(action: string, task: () => Promise<unknown>) {
    Alert.alert(action + "?", repo + " #" + p.number + " · " + (p.user || machine) + "\nThis changes the pull request for everyone.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Confirm",
        onPress: async () => {
          setBusy(true);
          setError("");
          setNotice("");
          try {
            await task();
            setNotice("Review updated.");
            setReload((n) => n + 1);
          } catch (e) {
            setError(String(e));
          } finally {
            setBusy(false);
          }
        },
      },
    ]);
  }
  const current = detail?.reviewers ?? [];
  const matches = new Map<string, ForgeReviewer>();
  const q = query.trim().replace(/^@/, "").toLowerCase();
  for (const r of [...current, ...people]) if (r.team || r.login.toLowerCase() !== p.author?.toLowerCase()) matches.set(key(r), r);
  if (/^[a-z0-9._-]+$/.test(q) && q !== p.author?.toLowerCase() && !matches.has("user:" + q))
    matches.set("user:" + q, { team: false, login: q, name: "Request by username" });
  const card = { backgroundColor: c.card, padding: 14, borderRadius: 12, gap: 8 };
  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen
        options={{
          title: "#" + p.number,
          headerRight: () =>
            file ? (
              <HeaderButton label="Files" onPress={() => setFile(undefined)} />
            ) : (
              <HeaderButton label="Refresh" disabled={busy || !online} onPress={() => setReload((n) => n + 1)} />
            ),
        }}
      />
      {!online ? (
        <Banner tone="info" text="Offline" />
      ) : error ? (
        <Banner tone="error" text={error} />
      ) : notice ? (
        <Banner tone="info" text={notice} />
      ) : null}
      <ScrollView horizontal style={{ flexGrow: 0 }} contentContainerStyle={{ padding: 12 }}>
        <Choice
          value={tab}
          options={["Overview", "Files", "Discussion", "Commits", "Reviewers"].map((value) => ({
            value,
            label: value === "Files" && files ? "Files · " + files.length : value,
          }))}
          onChange={(v) => {
            setTab(v);
            setFile(undefined);
          }}
        />
      </ScrollView>
      {file ? (
        <Diff file={file} />
      ) : tab === "Files" ? (
        <FlatList
          data={files ?? []}
          keyExtractor={(f, i) => f.path + i}
          contentContainerStyle={{ gap: 8, padding: 12 }}
          ListEmptyComponent={<Text style={{ color: c.sec }}>{files ? "No file changes." : error ? "" : "Loading diff…"}</Text>}
          renderItem={({ item: f }) => (
            <Pressable onPress={() => setFile(f)} style={card}>
              <Text style={{ color: c.text, fontFamily: mono }}>{f.path}</Text>
              <Text style={{ color: c.sec }}>
                {f.kind} <Text style={{ color: c.green }}>+{f.additions}</Text> <Text style={{ color: c.red }}>−{f.deletions}</Text>
              </Text>
            </Pressable>
          )}
        />
      ) : (
        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ gap: 12, padding: 14, paddingBottom: 52 }}>
          <Text selectable style={{ color: c.sec }}>
            {repo} #{p.number} {p.author ? "· " + p.author : ""}
          </Text>
          <Text selectable style={{ color: c.text, fontSize: 20, fontWeight: "600" }}>
            {p.title}
          </Text>
          {detail?.warnings.map((text, i) => (
            <Banner key={i} tone="info" text={text} />
          ))}
          {!detail && !error && <Text style={{ color: c.sec }}>Loading…</Text>}
          {detail && tab === "Overview" && (
            <>
              {p.branch && (
                <Text style={{ color: c.acc }}>
                  {p.branch} → {p.base} {detail.head?.slice(0, 8)}
                </Text>
              )}
              <Markdown text={detail.body || "No description."} />
              <Label text="Requested reviewers" />
              <Text style={{ color: c.sec }}>{current.map((r) => r.login).join(", ") || "None"}</Text>
              {p.draft === "no" && p.user && p.user.toLowerCase() !== p.author?.toLowerCase() && (
                <Button
                  label="Approve pull request"
                  disabled={!online || busy || !detail.head}
                  onPress={() =>
                    confirm("Approve " + detail.head?.slice(0, 8), async () => {
                      const latest = await call(machine, "forge.detail", ref);
                      if (latest.head !== detail.head) throw Error("The pull request changed. Refresh and review again.");
                      return call(machine, "forge.approve", ref);
                    })
                  }
                />
              )}
            </>
          )}
          {detail &&
            tab === "Discussion" &&
            (detail.comments.length ? (
              detail.comments.map((x, i) => (
                <View key={i} style={card}>
                  <Text style={{ color: c.sec }}>{[x.author, x.state, x.at].filter(Boolean).join(" · ")}</Text>
                  {x.path && (
                    <Text style={{ color: c.acc }}>
                      {x.path}
                      {x.line ? ":" + x.line : ""}
                    </Text>
                  )}
                  <Markdown text={x.body ?? ""} />
                </View>
              ))
            ) : (
              <Text style={{ color: c.sec }}>No comments.</Text>
            ))}
          {detail &&
            tab === "Commits" &&
            (detail.commits.length ? (
              detail.commits.map((x) => (
                <View key={x.sha} style={card}>
                  <Text selectable style={{ color: c.sec }}>
                    {x.sha.slice(0, 8)} · {x.author}
                  </Text>
                  <Text selectable style={{ color: c.text }}>
                    {x.message}
                  </Text>
                </View>
              ))
            ) : (
              <Text style={{ color: c.sec }}>No commits.</Text>
            ))}
          {detail && tab === "Reviewers" && (
            <>
              <TextInput
                value={query}
                onChangeText={setQuery}
                autoCapitalize="none"
                placeholder="Find people or teams"
                placeholderTextColor={c.ter}
                style={{ ...card, color: c.text }}
              />
              {[...matches.values()]
                .filter((r) => (r.login + " " + (r.name ?? "")).toLowerCase().includes(q))
                .map((r) => {
                  const requested = !current.some((x) => key(x) === key(r));
                  const label = (requested ? "Request review from " : "Remove ") + (r.team ? "team " : "@") + r.login;
                  return (
                    <Button
                      key={key(r)}
                      label={label}
                      kind="plain"
                      disabled={busy || !online}
                      onPress={() =>
                        confirm(label, () =>
                          call(machine, "forge.setReviewers", { ...ref, requested, reviewers: [{ team: r.team, login: r.login }] }),
                        )
                      }
                    />
                  );
                })}
            </>
          )}
        </ScrollView>
      )}
    </View>
  );
}
