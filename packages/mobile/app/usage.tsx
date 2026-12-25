import { useState, useEffect, useMemo } from "react";
import { Stack, useLocalSearchParams } from "expo-router";
import { useIsFocused } from "expo-router/react-navigation";
import { ScrollView, Text, View, ActivityIndicator } from "react-native";
import type { Spend, Usage } from "@saturn/protocol";
import { cacheSavings, periodStart, modelKey, priced, totals, type UsagePeriod } from "@saturn/protocol/usage";
import { call, useStore } from "../src/store.ts";
import { Banner, Choice, HeaderButton } from "../src/ui.tsx";
import { useColors } from "../src/theme.ts";

const usd = (n: number | null) => (n === null ? "Unavailable" : n > 0 && n < 0.01 ? "< $0.01" : "$" + n.toFixed(2));
const pct = (n: number | null) => (n === null ? "—" : (100 * n).toFixed(1) + "%");

export default function UsageScreen() {
  const { machine } = useLocalSearchParams<{ machine: string }>();
  const c = useColors();
  const focused = useIsFocused();
  const connected = useStore((s) => s.machines[machine]?.conn === "open");
  const [period, setPeriod] = useState<UsagePeriod>("7");
  const [reload, setReload] = useState(0);
  const [usage, setUsage] = useState<Usage>();
  const [rows, setRows] = useState<Spend[]>();
  const [error, setError] = useState("");
  const [planError, setPlanError] = useState("");
  const [model, setModel] = useState("");
  useEffect(() => {
    if (!focused || !connected) return;
    let active = true;
    setUsage(undefined);
    setPlanError("");
    call(machine, "usage.get", { refresh: false }).then(
      (u) => {
        if (active) setUsage(u);
      },
      (e) => {
        if (active) setPlanError(String(e));
      },
    );
    return () => {
      active = false;
    };
  }, [machine, connected, focused, reload]);
  useEffect(() => {
    if (!focused || !connected) return;
    let active = true;
    setRows(undefined);
    setError("");
    call(machine, "usage.spend", { since: periodStart(period, Date.now()) }).then(
      (data) => {
        if (!active) return;
        setModel((key) => (data.some((r) => modelKey(r) === key) ? key : ""));
        setRows(data.map((r) => priced(r)));
      },
      (e) => {
        if (active) setError(String(e));
      },
    );
    return () => {
      active = false;
    };
  }, [machine, period, connected, focused, reload]);
  const options = useMemo(
    () => Array.from(new Map((rows ?? []).map((r) => [modelKey(r), r.agent + " · " + r.model])), ([value, label]) => ({ value, label })),
    [rows],
  );
  const selected = useMemo(() => (model ? (rows?.filter((r) => modelKey(r) === model) ?? []) : (rows ?? [])), [rows, model]);
  const sum = totals(selected);
  const savings = cacheSavings(selected, {});
  const card = { backgroundColor: c.card, padding: 16, borderRadius: 14, gap: 10 };
  const title = { color: c.text, fontSize: 18, fontWeight: "600" as const };
  const fact = (name: string, value: string) => (
    <View style={{ flexDirection: "row", gap: 8, flexWrap: "wrap" }}>
      <Text style={{ color: c.sec, flexGrow: 1 }}>{name}</Text>
      <Text selectable style={{ color: c.text, fontVariant: ["tabular-nums"] }}>
        {value}
      </Text>
    </View>
  );
  return (
    <ScrollView contentContainerStyle={{ padding: 16, gap: 14 }}>
      <Stack.Screen
        options={{
          title: "Usage",
          headerRight: () => <HeaderButton label="Refresh" disabled={!connected} onPress={() => setReload((n) => n + 1)} />,
        }}
      />
      <Text style={title}>{machine}</Text>
      {!connected ? (
        <Banner text="Machine offline" tone="info" />
      ) : (
        <>
          <Choice<UsagePeriod>
            value={period}
            onChange={setPeriod}
            options={[
              { value: "today", label: "Today" },
              { value: "24h", label: "24h" },
              { value: "7", label: "7d" },
              { value: "30", label: "30d" },
              { value: "90", label: "90d" },
            ]}
          />
          {error ? (
            <Banner text={error} tone="error" />
          ) : !rows ? (
            <ActivityIndicator />
          ) : rows.length === 0 ? (
            <Text style={{ color: c.sec }}>No recorded turns in this period.</Text>
          ) : (
            <>
              <Choice value={model} onChange={setModel} options={[{ value: "", label: "All models" }, ...options]} />
              <View style={card}>
                <Text style={title}>{sum.processed.toLocaleString()} tokens</Text>
                {fact("Input", sum.input.toLocaleString())}
                {fact("Output", sum.output.toLocaleString())}
                {fact("Cache reads", sum.cacheRead.toLocaleString())}
                {fact("Cache writes", sum.cacheWrite.toLocaleString())}
                {fact("Cache hit rate", pct(sum.hit))}
                {fact("Estimated cost", usd(sum.unpriced === sum.turns ? null : sum.cost))}
                {fact("Cache savings", usd(savings.amount))}
                {!!sum.unpriced && <Text style={{ color: c.orange }}>{sum.unpriced} records excluded from cost.</Text>}
                {!!savings.missing && (
                  <Text style={{ color: c.orange }}>{savings.missing.toLocaleString()} cached tokens without savings rates.</Text>
                )}
                <Text style={{ color: c.sec }}>
                  Saturn chats only. Estimates use reported costs or reference prices and exclude desktop overrides.
                </Text>
              </View>
            </>
          )}
          <Text style={title}>Plan limits</Text>
          {planError ? (
            <Banner text={planError} tone="error" />
          ) : !usage ? (
            <ActivityIndicator />
          ) : !usage.plans.length ? (
            <Text style={{ color: c.sec }}>No plan limits available.</Text>
          ) : (
            usage.plans.map((plan) => (
              <View key={plan.provider} style={card}>
                <Text style={title}>{plan.label}</Text>
                {plan.error && <Text style={{ color: c.orange }}>{plan.error}</Text>}
                {plan.windows.map((w) => (
                  <View key={w.label} style={{ gap: 6 }}>
                    {fact(w.label, pct(Math.max(0, Math.min(1, 1 - w.used / 100))) + " left")}
                    {w.resetsAt != null && <Text style={{ color: c.sec }}>Resets {new Date(w.resetsAt).toLocaleString()}</Text>}
                  </View>
                ))}
                {!!plan.fetchedAt && <Text style={{ color: c.sec }}>Checked {new Date(plan.fetchedAt).toLocaleString()}</Text>}
              </View>
            ))
          )}
        </>
      )}
    </ScrollView>
  );
}
