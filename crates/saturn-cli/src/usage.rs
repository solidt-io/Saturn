//! JSON reports for a single authenticated Saturn environment. Dates are UTC.
use crate::client::SaturnClient;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use saturn_base::protocol::{Spend, Usage};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

static RATES: LazyLock<BTreeMap<String, [f64; 4]>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../saturn-base/src/codex_rates.json"))
        .expect("bundled model prices")
});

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

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    records: u64,
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    processed: u64,
    unpriced_records: u64,
    cost_usd: Option<f64>,
    cache_savings_usd: Option<f64>,
    cache_read_without_rates: u64,
}

impl Summary {
    fn add(&mut self, r: &Spend) {
        self.records += u64::from(r.turns);
        self.input += r.input;
        self.output += r.output;
        self.cache_read += r.cache_read;
        self.cache_write += r.cache_write;
        self.processed += r.input + r.output + r.cache_read + r.cache_write;
        let rates = RATES.get(&r.model).filter(|_| r.agent == "codex");
        if let Some([input, _, read, _]) = rates {
            *self.cache_savings_usd.get_or_insert(0.) += r.cache_read as f64 * (input - read) / 1e6;
        } else {
            self.cache_read_without_rates += r.cache_read;
        }
        if let Some(cost) = r.cost {
            *self.cost_usd.get_or_insert(0.) += cost;
            self.unpriced_records += u64::from(r.unpriced);
        } else if let Some([input, output, read, write]) = rates {
            *self.cost_usd.get_or_insert(0.) += (input * r.input as f64
                + output * r.output as f64
                + read * r.cache_read as f64
                + write * r.cache_write as f64)
                / 1e6;
        } else {
            self.unpriced_records += u64::from(r.turns);
        }
    }

    fn value(&self, cost: bool) -> Value {
        let mut v = json!(self);
        let all_input = self.input + self.cache_read + self.cache_write;
        v["cacheHitRate"] =
            json!((all_input > 0).then(|| self.cache_read as f64 / all_input as f64));
        if self.cache_read == 0 {
            v["cacheSavingsUsd"] = json!(0.0);
        } else if self.cache_read_without_rates == self.cache_read {
            v["cacheSavingsUsd"] = Value::Null;
        }
        if !cost {
            for key in [
                "costUsd",
                "unpricedRecords",
                "cacheSavingsUsd",
                "cacheReadWithoutRates",
            ] {
                v.as_object_mut().unwrap().remove(key);
            }
        }
        v
    }
}

fn report(rows: Vec<Spend>, start: NaiveDate, end: NaiveDate, cost: bool) -> Result<Value> {
    let mut groups = BTreeMap::new();
    let mut totals = Summary::default();
    for row in rows {
        let day = DateTime::<Utc>::from_timestamp_millis(row.hour)
            .context("Invalid usage timestamp")?
            .date_naive();
        if day < start || day > end {
            continue;
        }
        totals.add(&row);
        groups
            .entry((day, row.agent.clone(), row.model.clone()))
            .or_insert_with(Summary::default)
            .add(&row);
    }
    let daily: Vec<_> = groups
        .into_iter()
        .map(|((date, provider, model), sum)| {
            let mut v = sum.value(cost);
            v["date"] = json!(date.to_string());
            v["provider"] = json!(provider);
            v["model"] = json!(model);
            v
        })
        .collect();
    Ok(
        json!({"since":start.to_string(),"until":end.to_string(),"timezone":"UTC","daily":daily,"total":totals.value(cost)}),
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
            let mut plans = json!(usage.plans);
            for plan in plans.as_array_mut().unwrap() {
                for window in plan["windows"].as_array_mut().unwrap() {
                    if let Some(used) = window["used"].as_f64() {
                        window["remaining"] = json!((100. - used).clamp(0., 100.));
                    }
                }
            }
            Ok(json!({"machine":usage.machine.name,"plans":plans}))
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
