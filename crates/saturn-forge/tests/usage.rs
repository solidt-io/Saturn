use base64::Engine;
use saturn_base::protocol::UsageWindow;
use saturn_forge::usage::*;
use serde_json::json;

const HOUR: i64 = 3_600_000;

fn ms(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s)
        .unwrap()
        .timestamp_millis()
}

fn win(label: &str, used: f64, resets_at: Option<i64>) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used,
        resets_at,
    }
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[test]
fn adds_claudes_per_model_weekly_limits_once() {
    let w = claude_windows(&json!({
      "five_hour": { "utilization": 10, "resets_at": "2026-11-25T03:00:00Z" },
      "seven_day": { "utilization": 30, "resets_at": "2026-11-30T00:00:00Z" },
      "seven_day_opus": { "utilization": 5, "resets_at": null },
      "limits": [
        { "kind": "session", "percent": 10, "resets_at": "2026-11-25T03:00:00Z" },
        { "kind": "weekly_scoped", "percent": 7, "resets_at": null, "scope": { "model": { "id": "x", "display_name": "Opus" } } },
        { "kind": "weekly_scoped", "percent": 42, "resets_at": "2026-11-30T00:00:00Z", "scope": { "model": { "id": "y", "display_name": "Fable" } } }
      ]
    }));
    let got: Vec<(&str, f64)> = w.iter().map(|x| (x.label.as_str(), x.used)).collect();
    assert_eq!(
        got,
        [
            ("5h", 10.0),
            ("week", 30.0),
            ("week opus", 5.0),
            ("week fable", 42.0)
        ]
    );
}

#[test]
fn reads_claude_windows_with_their_reset_times() {
    let w = claude_windows(&json!({
      "five_hour": { "utilization": 12.5, "resets_at": "2026-11-25T03:00:00Z" },
      "seven_day": { "utilization": 40, "resets_at": null },
      "seven_day_opus": null
    }));
    assert_eq!(
        w,
        [
            win("5h", 12.5, Some(ms("2026-11-25T03:00:00Z"))),
            win("week", 40.0, None)
        ]
    );
}

#[test]
fn reads_codex_windows() {
    let w = codex_windows(&json!({
      "rate_limit": {
        "primary_window": { "used_percent": 12, "limit_window_seconds": 18000, "reset_at": 1765600000 },
        "secondary_window": { "used_percent": 40, "limit_window_seconds": 604800, "reset_at": null }
      }
    }));
    assert_eq!(
        w,
        [
            win("5h", 12.0, Some(1_765_600_000_000)),
            win("week", 40.0, None)
        ]
    );
    assert_eq!(
        [
            span_label(2.0 * 86400.0),
            span_label(30.0 * 86400.0),
            span_label(3600.0)
        ],
        ["2d", "month", "1h"]
    );
}

#[test]
fn reads_antigravity_quota_groups() {
    let at = ms("2026-11-25T10:00:00Z");
    let w = antigravity_windows(
        &json!({
          "groups": [
            {
              "displayName": "Gemini models",
              "buckets": [
                { "bucketId": "gemini-pro-5h", "window": "5h", "remainingFraction": 0.75, "resetTime": "2026-11-25T12:00:00Z" },
                { "bucketId": "gemini-pro-weekly", "window": "weekly", "remainingFraction": 1, "resetTime": iso(at + 7 * 24 * HOUR) }
              ]
            },
            {
              "displayName": "Third party",
              "buckets": [
                { "bucketId": "3p-weekly", "window": "weekly", "remainingFraction": 0.1, "resetTime": "2026-11-28T00:00:00Z" },
                { "bucketId": "3p-off", "window": "5h", "remainingFraction": 0, "disabled": true }
              ]
            }
          ]
        }),
        at,
    );
    assert_eq!(
        w,
        [
            win("5h Gemini", 25.0, Some(ms("2026-11-25T12:00:00Z"))),
            win("week Gemini", 0.0, None),
            win("week Claude & GPT", 90.0, Some(ms("2026-11-28T00:00:00Z")))
        ]
    );
}

#[test]
fn reads_flat_antigravity_buckets_and_keeps_group_names_for_named_families() {
    let w = antigravity_windows(
        &json!({ "buckets": [{ "bucketId": "gemini-argon-5h", "window": "5h", "remainingFraction": 1.5 }] }),
        0,
    );
    assert_eq!(w, [win("5h Gemini Argon", 0.0, None)]);
}

#[test]
fn parses_agy_tokens_and_go_keyring_encodings() {
    let raw =
        json!({ "token": { "access_token": "a", "expiry": "2026-11-25T10:00:00Z" } }).to_string();
    assert_eq!(
        agy_token(&raw),
        Some(AgyToken {
            access: "a".into(),
            expiry: Some(ms("2026-11-25T10:00:00Z"))
        })
    );
    assert_eq!(agy_token("{}"), None);
    assert_eq!(agy_token("not json"), None);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&raw);
    assert_eq!(decode_go_keyring(&format!("go-keyring-base64:{b64}")), raw);
    assert_eq!(
        decode_go_keyring(&format!("go-keyring-base64:{}", b64.trim_end_matches('='))),
        raw
    );
    let hex: String = raw.bytes().map(|b| format!("{b:02x}")).collect();
    assert_eq!(decode_go_keyring(&format!("go-keyring-encoded:{hex}")), raw);
    assert_eq!(decode_go_keyring(&raw), raw);
}

#[test]
fn reads_grok_credentials_and_credit_periods() {
    assert_eq!(
        grok_token(
            &json!({ "https://accounts.x.ai/sign-in": { "key": "k", "auth_mode": "oauth" } })
        )
        .as_deref(),
        Some("k")
    );
    assert_eq!(
        grok_token(
            &json!({ "https://accounts.x.ai/sign-in": { "key": "k", "auth_mode": "api_key" } })
        ),
        None
    );
    assert_eq!(grok_token(&json!({})), None);
    let end = "2026-12-01T00:00:00Z";
    assert_eq!(
        grok_windows(
            &json!({ "config": { "creditUsagePercent": 12, "currentPeriod": { "type": "USAGE_PERIOD_TYPE_WEEKLY", "start": "2026-11-24T00:00:00Z", "end": end } } })
        ),
        [win("week", 12.0, Some(ms(end)))]
    );
    assert_eq!(
        grok_windows(
            &json!({ "config": { "currentPeriod": { "type": "USAGE_PERIOD_TYPE_MONTHLY", "start": "2026-11-01T00:00:00Z", "end": end } } })
        ),
        [win("month", 0.0, Some(ms(end)))]
    );
}

#[test]
fn reads_cursor_plan_usage() {
    let w = cursor_windows(&json!({
      "billingCycleStart": "1763000000000",
      "billingCycleEnd": "1765600000000",
      "planUsage": { "totalPercentUsed": 33.3, "autoPercentUsed": 10, "apiPercentUsed": 120 }
    }));
    let end = Some(1_765_600_000_000);
    assert_eq!(
        w,
        [
            win("month", 33.3, end),
            win("month cursor models", 10.0, end),
            win("month other models", 100.0, end)
        ]
    );
}

#[test]
fn reads_opencode_go_windows() {
    let w = opencode_windows(
        &json!({ "usage": { "rolling": { "percent": 4, "resetsAt": "2026-11-25T12:00:00Z" }, "weekly": { "percent": 20 }, "monthly": null } }),
    );
    assert_eq!(
        w,
        [
            win("5h", 4.0, Some(ms("2026-11-25T12:00:00Z"))),
            win("week", 20.0, None)
        ]
    );
}

#[test]
fn reads_mistral_budgets() {
    let w = mistral_windows(&json!({
      "vibe_budget": { "usage_percentage": 27.97, "initial_budget": 127.5, "reset_at": "2026-12-01T00:00:00Z" },
      "api_budget": { "usage_percentage": 0, "reset_at": "2026-12-01T00:00:00Z" },
      "usage_percentage": 27.97
    }));
    assert_eq!(
        w,
        [
            win("month", 27.97, Some(ms("2026-12-01T00:00:00Z"))),
            win("month API", 0.0, Some(ms("2026-12-01T00:00:00Z")))
        ]
    );
}

#[test]
fn reads_keys_from_a_dotenv_file() {
    assert_eq!(
        env_value(
            "# x\nOTHER=1\nexport MISTRAL_API_KEY='abc'\n",
            "MISTRAL_API_KEY"
        )
        .as_deref(),
        Some("abc")
    );
    assert_eq!(env_value("MISTRAL_API_KEY=\n", "MISTRAL_API_KEY"), None);
    assert_eq!(
        env_value("MISTRAL_API_KEY=\"x y\"\r\n", "MISTRAL_API_KEY").as_deref(),
        Some("x y")
    );
}

#[test]
fn reports_machine_stats() {
    let m = machine("box", 2, 5);
    assert_eq!((m.name.as_str(), m.agents, m.sessions), ("box", 2, 5));
    assert!((0.0..=100.0).contains(&m.cpu));
    assert!(m.mem_used <= m.mem_total);
    if cfg!(target_os = "linux") {
        assert_eq!(m.platform, "linux");
        assert!(m.mem_total > 0 && m.uptime > 0.0);
    }
}
