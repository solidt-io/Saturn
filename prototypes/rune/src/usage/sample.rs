//! Synthetic telemetry for the disconnected demo. No machine or credentials
//! are inspected. Changing periods selects a subset of the same hourly rows.
use super::*;
use saturn_base::protocol::{Gpu, MachineStats, PlanUsage, UsageWindow};

pub(super) fn hosts(now: i64, since: i64, history_start: i64) -> BTreeMap<String, Host> {
    const GB: u64 = 1 << 30;
    [("", "thor"), ("sample-runner", "sample-runner")]
        .into_iter()
        .enumerate()
        .map(|(i, (key, name))| {
            let local = i == 0;
            let mem = if local { 32 * GB } else { 16 * GB };
            let report = Report {
                plans: vec![PlanUsage {
                    provider_snapshot: false,
                    overage_enabled: None,
                    account_key: Some("sample-account".into()),
                    provider: "codex".into(),
                    label: "Codex".into(),
                    source: "Sample usage".into(),
                    windows: vec![
                        UsageWindow {
                            label: "5h".into(),
                            used: 38.,
                            resets_at: Some(now + 3 * HOUR),
                        },
                        UsageWindow {
                            label: "week".into(),
                            used: 65.,
                            resets_at: Some(now + 4 * DAY),
                        },
                    ],
                    error: None,
                    fetched_at: now,
                }],
                machine: MachineStats {
                    name: name.into(),
                    platform: "Linux · sample".into(),
                    cpu: 22.,
                    mem_used: mem / 3,
                    mem_total: mem,
                    load: [2.24, 2.26, 1.76],
                    agents: if local { 3 } else { 1 },
                    sessions: if local { 6 } else { 2 },
                    uptime: 11000.,
                    gpus: if local {
                        vec![Gpu {
                            name: "GPU".into(),
                            util: 15.,
                            mem_used: 3 * GB,
                            mem_total: 12 * GB,
                            power: Some(21.),
                        }]
                    } else {
                        vec![]
                    },
                    power: local.then_some(68.),
                    pressure: Default::default(),
                },
            };
            let latest = now.div_euclid(HOUR) * HOUR;
            let spend = (0..)
                .map(|k| latest - k * HOUR)
                .take_while(|hour| *hour >= since)
                .filter_map(|hour| {
                    let h = hour / HOUR;
                    let turn =
                        (h * 31 + h.div_euclid(24) * 17 + 23 * i as i64).rem_euclid(11) as u32;
                    if turn < 4 {
                        return None;
                    }
                    let n = turn as u64;
                    let codex = local || h % 3 != 0;
                    Some(Spend {
                        agent: if codex { "codex" } else { "claude" }.into(),
                        model: if codex {
                            if h % 3 == 0 {
                                "gpt-6.2-sol"
                            } else {
                                "gpt-6.3-astra"
                            }
                        } else {
                            "sample-model"
                        }
                        .into(),
                        turns: turn,
                        input: n * 1250,
                        output: n * 388,
                        cache_read: n * 4963,
                        cache_write: n * 147,
                        unpriced: 0,
                        cost: (!codex).then_some(n as f64 * 0.019),
                        hour,
                        session_id: Some(if local {
                            (h % 3).to_string()
                        } else {
                            "sample".into()
                        }),
                    })
                })
                .collect();
            let count = ((now - history_start) / 60_000).clamp(2, 240);
            let history = (0..count)
                .map(|j| {
                    let phase = (j + 27 * i as i64) as f64;
                    let cpu = (23.
                        + 11. * (phase / 18.).sin()
                        + 6. * (phase / 3.5).sin()
                        + if j % 33 == 10 { 41. } else { 0. })
                    .clamp(0., 100.);
                    Sample {
                        at: history_start + j * (now - history_start) / (count - 1),
                        cpu,
                        mem_used: (mem as f64
                            * (0.39 + 0.07 * (phase / 28.).sin() + 0.004 * phase.cos()))
                            as u64,
                        mem_total: mem,
                        gpu: local.then_some(11. + 6. * (phase / 8.).sin() + 0.2 * cpu),
                        gpu_mem: None,
                        gpu_mem_total: None,
                        power: local.then_some(37. + cpu * 1.35),
                        gpu_power: None,
                    }
                })
                .collect();
            (
                key.into(),
                Host {
                    name: name.into(),
                    report: Some(report),
                    reports_received: 0,
                    spend,
                    history,
                    error: None,
                    ..Default::default()
                },
            )
        })
        .collect()
}
