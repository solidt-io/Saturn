//! JSON reports for a single authenticated Saturn environment. Dates are UTC.
use crate::client::SaturnClient;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use saturn_base::meter::{Totals, WindowState};
use saturn_base::protocol::{Spend, Usage};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn range(args: &[String], today: NaiveDate) -> Result<(NaiveDate, NaiveDate)> {
    let (mut since, mut until) = (None, None);
    for option in args.chunks(2) {
        let field = match option[0].as_str() {
            "--since" => &mut since,
            "--until" => &mut until,
            other => anyhow::bail!("Unknown usage option {other}"),
        };
        ensure!(field.is_none(), "Repeated {}", option[0]);
        let date = option.get(1).context("Expected YYYY-MM-DD")?;
        *field = Some(NaiveDate::parse_from_str(date, "%Y-%m-%d").context("Expected YYYY-MM-DD")?);
    }
    let end = until.unwrap_or(today);
    let start = since.unwrap_or(end);
    ensure!(start <= end, "--since must be on or before --until");
    Ok((start, end))
}

fn value(sum: &Totals, cost: bool) -> Value {
    let [input, output, read, write] = sum.tokens;
    let mut result = json!({"records":sum.turns,"input":input,"output":output,"cacheRead":read,"cacheWrite":write,
        "processed":sum.processed(),"cacheHitRate":sum.hit().map(|n|n/100.)});
    if cost {
        result["unpricedRecords"] = json!(sum.unpriced);
        result["costUsd"] = json!(sum.priced());
        result["cacheSavingsUsd"] = json!(sum.saved());
        result["cacheReadWithoutRates"] = json!(sum.missing);
        let [input, output, read, write] = sum.estimated;
        result["costBreakdown"] = json!({
            "reported":{"records":sum.reported_records,"usd":sum.reported},
            "estimated":{"records":sum.estimated_records,"inputUsd":input,"outputUsd":output,"cacheReadUsd":read,"cacheWriteUsd":write}
        });
    }
    result
}

fn limits(usage: &Usage, now: i64) -> Value {
    let plans = usage
        .plans
        .iter()
        .map(|plan| {
            let mut item = json!(plan);
            item["status"] = json!(plan.status_at(now));
            for (window, row) in plan
                .windows
                .iter()
                .zip(item["windows"].as_array_mut().unwrap())
            {
                row["status"] = json!(match window.state_at(now) {
                    WindowState::Current => "available",
                    WindowState::Expired => "expired",
                    WindowState::Unavailable => "unavailable",
                });
                row["remaining"] = json!(window.remaining_at(now));
            }
            item
        })
        .collect::<Vec<_>>();
    json!({"machine":usage.machine.name,"plans":plans})
}

fn report(rows: Vec<Spend>, start: NaiveDate, end: NaiveDate, cost: bool) -> Result<Value> {
    let mut groups = BTreeMap::new();
    let mut totals = Totals::default();
    for row in rows {
        let day = DateTime::<Utc>::from_timestamp_millis(row.hour)
            .context("Invalid usage timestamp")?
            .date_naive();
        if day < start || day > end {
            continue;
        }
        totals.add(&row, None);
        groups
            .entry((day, row.agent.clone(), row.model.clone()))
            .or_insert_with(Totals::default)
            .add(&row, None);
    }
    let daily: Vec<_> = groups
        .into_iter()
        .map(|((date, provider, model), sum)| {
            let mut v = value(&sum, cost);
            v["date"] = json!(date.to_string());
            v["provider"] = json!(provider);
            v["model"] = json!(model);
            v
        })
        .collect();
    Ok(
        json!({"since":start.to_string(),"until":end.to_string(),"timezone":"UTC","daily":daily,"total":value(&totals,cost)}),
    )
}

pub async fn query(c: &SaturnClient, args: &[String]) -> Result<Value> {
    match args.first().map(String::as_str) {
        Some("limits") => {
            ensure!(
                args.len() == 1,
                "usage limits reads the current cached limits"
            );
            let usage: Usage = c.call_as("usage.get", json!({"refresh":false})).await?;
            Ok(limits(&usage, Utc::now().timestamp_millis()))
        }
        Some(mode @ ("tokens" | "cost")) => {
            let (start, end) = range(&args[1..], Utc::now().date_naive())?;
            let since = start
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp_millis();
            let rows = c.call_as("usage.spend", json!({"since":since})).await?;
            report(rows, start, end, mode == "cost")
        }
        _ => anyhow::bail!("Expected usage limits, tokens or cost"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aggregates_daily_by_provider_and_preserves_partial_rates() {
        let date = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        let row = Spend {
            session_id: None,
            agent: "codex".into(),
            model: "gpt-6.2-sol".into(),
            hour: 0,
            turns: 1,
            input: 100,
            output: 50,
            cache_read: 800,
            cache_write: 100,
            cost: None,
            unpriced: 1,
        };
        let other = Spend {
            agent: "other".into(),
            cost: Some(1.0),
            unpriced: 0,
            ..row.clone()
        };
        let result = report(
            vec![
                row.clone(),
                other,
                Spend {
                    hour: 3_600_000,
                    ..row.clone()
                },
                Spend {
                    hour: 86_400_000,
                    ..row
                },
            ],
            date,
            date,
            true,
        )
        .unwrap();
        assert_eq!(result["daily"].as_array().unwrap().len(), 2);
        let total = &result["total"];
        assert_eq!(total["processed"], 3150);
        assert_eq!(total["cacheHitRate"], 0.8);
        assert_eq!(total["cacheReadWithoutRates"], 800);
        assert!((total["costUsd"].as_f64().unwrap() - 1.00206).abs() < 1e-8);
        assert!((total["cacheSavingsUsd"].as_f64().unwrap() - 0.00304).abs() < 1e-8);
    }

    #[test]
    fn validates_date_options() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        assert_eq!(range(&[], today).unwrap(), (today, today));
        for arg in [
            "--since",
            "--until 2026-02-29",
            "--since 2026-01-02",
            "--extra 2025-01-01",
        ] {
            assert!(
                range(
                    &arg.split_whitespace().map(String::from).collect::<Vec<_>>(),
                    today
                )
                .is_err()
            );
        }
    }
}

#[test]
fn status_and_json_show_expiry_partial_billing_and_missing_limits_consistently() {
    let usage:Usage=serde_json::from_value(json!({
        "machine":{"name":"box","platform":"test","cpu":1.0,"memUsed":1,"memTotal":2,"load":[0.,0.,0.],"agents":0,"sessions":0,"uptime":0.},
        "plans":[
            {"label":"Vibe","provider":"mistral-vibe","error":"weekly data delayed","fetchedAt":1,"source":"fixture","overageEnabled":true,
                "windows":[{"label":"month","used":24,"resetsAt":80_000},{"label":"week","used":98,"resetsAt":2}]},
            {"label":"No data","provider":"none","source":"fixture","windows":[],"fetchedAt":1},
            {"label":"Login","provider":"login","source":"fixture","windows":[],"fetchedAt":1,"error":"Credentials expired"}
        ]
    })).unwrap();
    let report = limits(&usage, 2);
    let plans = &report["plans"];
    assert_eq!(plans[0]["status"], "partial");
    assert_eq!(plans[0]["windows"][0]["remaining"], 76.);
    assert_eq!(plans[0]["windows"][1]["status"], "expired");
    assert!(plans[0]["windows"][1]["remaining"].is_null());
    assert_eq!(plans[0]["overageEnabled"], true);
    assert_eq!(plans[1]["status"], "empty");
    assert_eq!(plans[2]["status"], "unavailable");
    assert!(plans[2].get("overageEnabled").is_none());
    let lines = crate::cli::usage_lines(&usage, 2).join("\n");
    assert!(lines.contains("may be billed") && lines.contains("24%"));
    assert!(lines.contains("window expired") && !lines.contains("98%"));
    assert!(lines.contains("No usage reported") && lines.contains("Credentials expired"));
}
