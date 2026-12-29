//! Agent and machine usage. The daemon owns telemetry. The UI only requests
//! samples for the currently visible period and applies display filters locally.
mod budget;
mod chart;
mod data;
mod sample;
mod view;

use crate::State;
use chrono::Local;
use data::{Model, Period, Rates, Summary};
use rune_ui::{TextEdit, Tx};
use saturn_base::protocol::{Sample, Spend, Usage as Report};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) use budget::composer;
pub use view::render;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

#[derive(Default, Copy, Clone, PartialEq)]
enum Tab {
    #[default]
    Agents,
    Compute,
}
#[derive(Default, Clone, Copy, PartialEq)]
enum Span {
    Hour,
    #[default]
    Day,
    Week,
}
impl Span {
    fn millis(self) -> i64 {
        match self {
            Span::Hour => HOUR,
            Span::Day => DAY,
            Span::Week => 7 * DAY,
        }
    }
}

#[derive(Default)]
struct Host {
    name: String,
    report: Option<Report>,
    reports_received: u64,
    spend: Vec<Spend>,
    history: Vec<Sample>,
    error: Option<String>,
    activity_error: Option<String>,
    report_pending: bool,
    activity_pending: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    Host,
    Agent,
    Session,
    Model,
}
type SessionKey = (String, String);

#[derive(Default)]
pub struct Usage {
    budget: budget::Budget,
    tab: Tab,
    breakdown: bool,
    period: Period,
    cost: bool,
    span: Span,
    machine: String,
    scope: Option<String>,
    agent: Option<String>,
    session: Option<SessionKey>,
    model: Option<Model>,
    menu: Option<Filter>,
    hosts: BTreeMap<String, Host>,
    pending: usize,
    generation: u64,
    now: i64,
    next: f64,
    summary: Summary,
    hover: Option<(&'static str, usize)>,
    prices: BTreeMap<Model, Rates>,
    inputs: Option<BTreeMap<Model, [TextEdit; 4]>>,
    saving: bool,
    reading_prices: Option<u64>,
    price_load_error: Option<String>,
    price_error: Option<String>,
}

impl Usage {
    fn hosts(&self) -> impl Iterator<Item = (&String, &Host)> {
        self.hosts
            .iter()
            .filter(|(key, _)| self.scope.as_ref().is_none_or(|name| name == *key))
    }

    fn rebuild(&mut self) {
        self.summary = Summary::compute(self);
        if self.tab == Tab::Agents
            && self.pending == 0
            && !self.hosts().any(|(_, h)| h.activity_error.is_some())
        {
            if self
                .session
                .as_ref()
                .is_some_and(|id| !self.summary.sessions.contains(id))
            {
                self.session = None;
                self.summary = Summary::compute(self);
            }
            if self
                .model
                .as_ref()
                .is_some_and(|model| !self.summary.choices.contains(model))
            {
                self.model = None;
                self.summary = Summary::compute(self);
            }
        }
        if let Some(inputs) = &mut self.inputs {
            for model in self.summary.models.keys() {
                inputs
                    .entry(model.clone())
                    .or_insert_with(|| model.inputs(&self.prices));
            }
        }
    }

    fn change(&mut self) {
        self.menu = None;
        self.hover = None;
        self.rebuild();
    }
}

pub fn open(s: &mut State, tx: &mut Tx) {
    s.usage.menu = None;
    s.usage.hover = None;
    tx.focus("usage-page", false);
    load(s, false, tx);
    fetch_prices(s);
}

fn fetch_prices(s: &mut State) {
    if s.sample || s.usage.saving || s.usage.inputs.is_some() {
        return;
    }
    let ticket = s.sequence;
    s.usage.reading_prices = Some(ticket);
    s.usage.price_load_error = None;
    s.request("", "app.get", json!({}), move |s, result, _| {
        let u = &mut s.usage;
        if u.reading_prices != Some(ticket) {
            return;
        }
        u.reading_prices = None;
        match result.and_then(parse_prices) {
            Ok(prices) => {
                u.prices = prices;
                u.rebuild();
            }
            Err(message) => {
                u.price_load_error = Some(format!(
                    "Model prices unavailable · {message} · Refresh to retry."
                ))
            }
        }
    });
}

fn parse_prices(value: Value) -> Result<BTreeMap<Model, Rates>, String> {
    let Some(entries) = value.get("usage_prices").filter(|v| !v.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let invalid = || "Invalid saved price entries".to_string();
    let mut prices = BTreeMap::new();
    for row in entries.as_array().ok_or_else(invalid)? {
        let rates: Rates = serde_json::from_value(row["rates"].clone()).map_err(|_| invalid())?;
        let model = Model(
            row["agent"].as_str().ok_or_else(invalid)?.into(),
            row["model"].as_str().ok_or_else(invalid)?.into(),
        );
        if !data::valid(rates) || prices.insert(model, rates).is_some() {
            return Err(invalid());
        }
    }
    Ok(prices)
}

pub(crate) fn changed(s: &mut State, machine: &str, data: Value) {
    if s.sample {
        return;
    }
    let Ok(report) = serde_json::from_value::<Report>(data) else {
        return;
    };
    budget::changed(s, machine, &report);
    if s.page != "usage" {
        return;
    }
    let Some(host) = s.usage.hosts.get_mut(machine) else {
        return;
    };
    host.reports_received = host.reports_received.wrapping_add(1);
    host.report = Some(report);
    host.error = None;
    host.report_pending = false;
    s.usage.rebuild();
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let changed = budget::tick(s, now, tx);
    if now < s.usage.next || s.page != "usage" {
        return changed;
    }
    load(s, false, tx);
    true
}

fn load(s: &mut State, refresh: bool, tx: &mut Tx) {
    let u = &mut s.usage;
    u.now = Local::now().timestamp_millis();
    u.next = tx.clock() + 60.;
    tx.wake_at(u.next);
    u.generation = u.generation.wrapping_add(1);
    u.pending = 0;
    u.hover = None;
    u.menu = None;
    let since = u.period.start(u.now);
    let history = u.now - u.span.millis();
    if s.sample {
        u.hosts = sample::hosts(u.now, since, history);
        u.rebuild();
        return;
    }
    let mut tasks = Vec::new();
    u.hosts
        .retain(|key, _| s.machines.iter().any(|m| &m.key == key));
    if !u.hosts.contains_key(&u.machine) && !s.machines.iter().any(|m| m.key == u.machine) {
        u.machine.clear();
    }
    if u.scope
        .as_ref()
        .is_some_and(|id| !s.machines.iter().any(|m| &m.key == id))
    {
        u.scope = None;
    }
    for machine in &s.machines {
        let host = u.hosts.entry(machine.key.clone()).or_default();
        host.name = machine.name.clone();
        host.report_pending = false;
        host.activity_pending = false;
        host.activity_error = None;
        let wanted = if u.tab == Tab::Compute {
            u.machine == machine.key
        } else {
            u.scope.as_ref().is_none_or(|name| name == &machine.key)
        };
        if !machine.online {
            host.error = Some("Not connected.".into());
            host.activity_error = host.error.clone();
            host.spend.clear();
            host.history.clear();
            host.report = None;
            continue;
        }
        if !wanted && !refresh {
            continue;
        }
        host.error = None;
        host.report_pending = true;
        host.activity_pending = wanted;
        tasks.push((machine.key.clone(), "usage.get", json!({"refresh":refresh})));
        if wanted {
            let (method, args) = if u.tab == Tab::Agents {
                ("usage.spend", json!({"since":since,"bySession":true}))
            } else {
                ("usage.history", json!({"since":history,"points":240}))
            };
            tasks.push((machine.key.clone(), method, args));
        }
    }
    let generation = u.generation;
    u.pending = tasks.len();
    u.rebuild();
    for (machine, method, args) in tasks {
        let key = machine.clone();
        let received = s.usage.hosts[&key].reports_received;
        s.request(&machine, method, args, move |s, result, _| {
            let u = &mut s.usage;
            if generation != u.generation {
                return;
            }
            u.pending = u.pending.saturating_sub(1);
            if let Some(host) = u.hosts.get_mut(&key) {
                if method == "usage.get" {
                    host.report_pending = false;
                    if host.reports_received == received {
                        host.error = decode(result, &mut host.report).err();
                    }
                } else {
                    host.activity_pending = false;
                    host.activity_error = if method == "usage.spend" {
                        decode(result, &mut host.spend)
                    } else {
                        decode(result, &mut host.history)
                    }
                    .err();
                }
            }
            u.rebuild();
        });
    }
}

fn decode<T: DeserializeOwned + Default>(
    result: Result<Value, String>,
    dst: &mut T,
) -> Result<(), String> {
    *dst = T::default();
    *dst = serde_json::from_value(result?).map_err(|e| e.to_string())?;
    Ok(())
}

fn period(s: &mut State, period: Period, tx: &mut Tx) {
    if s.usage.period != period {
        s.usage.period = period;
        load(s, false, tx);
    }
}

fn prices(s: &mut State) {
    let u = &mut s.usage;
    u.price_error = None;
    if u.reading_prices.is_some() || u.price_load_error.is_some() {
        return;
    }
    if u.inputs.take().is_none() {
        u.inputs = Some(
            u.summary
                .models
                .keys()
                .map(|model| (model.clone(), model.inputs(&u.prices)))
                .collect(),
        );
    }
}

fn save_price(s: &mut State, key: &Model, reset: bool, tx: &mut Tx) {
    let u = &mut s.usage;
    if u.saving || u.reading_prices.is_some() || u.price_load_error.is_some() {
        return;
    }
    u.price_error = None;
    let Some(inputs) = u.inputs.as_ref().and_then(|prices| prices.get(key)) else {
        return;
    };
    let mut prices = u.prices.clone();
    if reset {
        prices.remove(key);
    } else {
        let rates =
            std::array::from_fn(|i| inputs[i].text.trim().parse::<f64>().unwrap_or(f64::NAN));
        if !data::valid(rates) {
            u.price_error =
                Some("Enter four prices between 0 and 1,000,000 USD per million tokens.".into());
            return;
        }
        prices.insert(key.clone(), rates);
    }
    let data: Vec<_> = prices
        .iter()
        .map(|(model, rates)| json!({"agent":model.0,"model":model.1,"rates":rates}))
        .collect();
    let model = key.clone();
    let finish = move |s: &mut State, result: Result<Value, String>, _: &mut Tx| {
        let u = &mut s.usage;
        u.saving = false;
        if let Err(error) = result {
            u.price_error = Some(error);
            return;
        }
        u.prices = prices;
        if let Some(rows) = &mut u.inputs {
            rows.insert(model.clone(), model.inputs(&u.prices));
        }
        u.rebuild();
    };
    if s.sample {
        finish(s, Ok(Value::Null), tx);
    } else {
        u.saving = true;
        let entries = (!data.is_empty()).then_some(data);
        s.request(
            "",
            "app.set",
            json!({"patch":{"usage_prices":entries}}),
            finish,
        );
    }
}

#[cfg(test)]
mod tests;
