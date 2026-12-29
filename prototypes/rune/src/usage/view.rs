use super::*;
use crate::{
    Appearance,
    style::{c, icon, label, spring, surface},
};
use chart::{Chart, compact, dollars, gb};
use rune_ui::{Align, Cx, El, Key, KeyEvent, ScrollSpec, TextStyle, col, el, row, text_input};
use saturn_base::protocol::UsageWindow;

const KINDS: [&str; 4] = ["Input", "Output", "Cache read", "Cache write"];

fn button(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .center()
        .h(28.)
        .radius(14.)
        .hover(c(t.hover))
}
fn pill(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    button(key, title, t)
        .px(12.)
        .h(30.)
        .fill(c(t.button))
        .border(1., c(t.border))
        .child(label(title, 13., 500., t.text))
}
fn segment(t: &Appearance) -> El {
    row()
        .center_y()
        .padding(2.)
        .radius(14.)
        .fill(c(t.side).alpha(0.52))
}
fn option(key: impl Into<String>, title: &str, on: bool, t: &Appearance) -> El {
    let option = button(key, title, t).h(23.).px(12.).child(label(
        title,
        12.,
        400.,
        if on { t.text } else { t.muted },
    ));
    if on { option.fill(c(t.button)) } else { option }
}
fn filters() -> El {
    row().w_full().center_y().flex_wrap().gap(8.)
}
fn group(t: &Appearance) -> El {
    col()
        .w_full()
        .radius(13.)
        .border(1., c(t.divider))
        .fill(c(t.panel))
}
fn line() -> El {
    row().w_full().px(14.).py(10.).center_y().gap(8.)
}
fn sep(t: &Appearance) -> El {
    el().w_full().h(1.).fill(c(t.divider))
}
fn hint(text: impl Into<String>, t: &Appearance) -> El {
    label(text, 12., 400., t.dim).wrap()
}

fn header(s: &State) -> El {
    let t = &s.theme;
    let (glyph, title) = s
        .nav
        .iter()
        .find(|(_, _, action)| action == "usage")
        .map(|(i, l, _)| (i.as_str(), l.as_str()))
        .unwrap_or(("usage", "Usage"));
    let mut seg = segment(t);
    for (id, name, tab) in [
        ("agents", "Agents", Tab::Agents),
        ("compute", "Compute", Tab::Compute),
    ] {
        seg = seg.child(
            option(format!("usage-{id}"), name, s.usage.tab == tab, t).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    if s.usage.tab != tab {
                        s.usage.tab = tab;
                        load(s, false, tx);
                    }
                },
            ),
        );
    }
    filters()
        .pb(12.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(
            el().size(26., 26.)
                .center()
                .radius(8.)
                .fill(c(t.ink))
                .child(icon(glyph, 16., 0xffffff)),
        )
        .child(label(title, 16., 650., t.text))
        .child(spring())
        .child(
            button("usage-close", "Close usage", t)
                .w(28.)
                .child(icon("x", 16., t.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("chat", tx)),
        )
        .child(seg)
        .child(
            button("usage-refresh", "Refresh", t)
                .w(28.)
                .child(icon("refresh", 15., t.muted))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    load(s, true, tx);
                    fetch_prices(s);
                }),
        )
}

fn name(s: &State, key: &SessionKey) -> String {
    let (machine, id) = key;
    let host = s
        .usage
        .hosts
        .get(machine)
        .map(|h| h.name.as_str())
        .unwrap_or("Local");
    let title = s
        .sessions
        .iter()
        .find(|r| &r.id == id && s.machine(id) == machine)
        .map(|r| r.title.as_str())
        .unwrap_or(id);
    format!("{host} · {title}")
}

impl Filter {
    fn id(self) -> &'static str {
        match self {
            Self::Host => "usage-environment",
            Self::Agent => "usage-provider",
            Self::Session => "usage-session",
            Self::Model => "usage-model",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Host => "All environments",
            Self::Agent => "All providers",
            Self::Session => "All sessions",
            Self::Model => "All models",
        }
    }
    fn picked(self, s: &State) -> String {
        let u = &s.usage;
        match self {
            Self::Host => u
                .scope
                .as_ref()
                .and_then(|k| u.hosts.get(k))
                .map(|h| h.name.clone()),
            Self::Agent => u.agent.clone(),
            Self::Session => u.session.as_ref().map(|key| name(s, key)),
            Self::Model => u.model.as_ref().map(Model::title),
        }
        .unwrap_or_else(|| self.label().into())
    }
    fn button(self, s: &State) -> El {
        let t = &s.theme;
        button(self.id(), self.label(), t)
            .h(31.)
            .px(10.)
            .gap(10.)
            .radius(8.)
            .max_w_frac(1.)
            .fill(c(t.background))
            .border(1., c(t.border))
            .child(label(self.picked(s), 13., 400., t.text).shrink().truncate())
            .child(icon("updown", 12., t.muted))
            .on_press(move |s: &mut State| s.usage.menu = Some(self))
    }
    fn menu(self, s: &State, cx: &mut Cx<State>) -> El {
        let t = &s.theme;
        let u = &s.usage;
        let mut choices = vec![self.label().to_string()];
        match self {
            Self::Host => choices.extend(u.hosts.values().map(|h| h.name.clone())),
            Self::Agent => choices.extend(u.summary.agents.iter().cloned()),
            Self::Session => choices.extend(u.summary.sessions.iter().map(|k| name(s, k))),
            Self::Model => choices.extend(u.summary.choices.iter().map(Model::title)),
        }
        let [x, y, w, h] = cx.window_layout("usage-page").unwrap_or([
            0.,
            0.,
            cx.window_width(),
            cx.window_height(),
        ]);
        let [left, top, _, height] =
            cx.window_layout(self.id())
                .unwrap_or([x + 20., y + 40., 0., 30.]);
        let width = (w - 32.).clamp(150., 380.);
        let y = (top + height - y + 3.).clamp(0., (h - 135.).max(0.));
        let x = (left - x).clamp(0., (w - width).max(0.));
        let mut panel = col()
            .key("usage-chooser")
            .role("dialog")
            .label(self.label())
            .padding(6.)
            .w(width)
            .max_h((h - y - 12.).clamp(100., 390.))
            .fill(c(t.panel))
            .radius(12.)
            .border(1., c(t.border))
            .modal_tx(true, |s: &mut State, _| s.usage.menu = None)
            .pin(Some(x), Some(y), None, None);
        let mut list = col().w_full().min_h(0.).shrink().scroll(ScrollSpec {
            stick_bottom: false,
        });
        let selected = self.picked(s);
        for (i, title) in choices.into_iter().enumerate() {
            let mut item = button(format!("{}-{i}", self.id()), &title, t)
                .w_full()
                .px(10.)
                .h(30.)
                .radius(7.)
                .child(
                    label(&title, 13., 400., t.text)
                        .grow(1.)
                        .shrink()
                        .truncate(),
                );
            if selected == title {
                item = item.fill(c(t.selected));
            }
            list = list.child(item.on_press(move |s: &mut State, tx: &mut Tx| {
                let u = &mut s.usage;
                let index = i.checked_sub(1);
                match self {
                    Self::Host => {
                        u.scope = index.and_then(|idx| u.hosts.keys().nth(idx).cloned());
                        load(s, false, tx);
                    }
                    Self::Agent => {
                        u.agent = index.map(|_| title.clone());
                        u.change();
                    }
                    Self::Session => {
                        u.session =
                            index.and_then(|idx| u.summary.sessions.iter().nth(idx).cloned());
                        u.change();
                    }
                    Self::Model => {
                        u.model = index.and_then(|idx| u.summary.choices.iter().nth(idx).cloned());
                        u.change();
                    }
                }
                tx.focus(self.id(), false);
            }));
        }
        panel = panel.child(list);
        panel
    }
}

fn table_row(t: &Appearance, values: [String; 6], head: bool) -> El {
    let mut line = row().w_full().h(34.).center_y();
    for (i, value) in values.into_iter().enumerate() {
        let color = if head || i == 1 { t.muted } else { t.text };
        line = line.child(
            label(value, 12., if head { 500. } else { 400. }, color)
                .px(14.)
                .shrink()
                .min_w(0.)
                .flex_basis(0.)
                .grow([1., 1.5, 1., 1.7, 1., 1.][i])
                .align(if i < 2 { Align::Start } else { Align::End })
                .truncate(),
        );
    }
    line
}

fn price_form(t: &Appearance, m: &Model, inputs: &[TextEdit; 4], index: usize) -> El {
    let mut fields = filters();
    for (i, input) in inputs.iter().enumerate() {
        let model = m.clone();
        let submit = m.clone();
        let field = text_input(input, TextStyle::new(13., 400.).lh(18.))
            .key(format!("usage-price-{index}-{i}"))
            .label(KINDS[i])
            .w(90.)
            .h(31.)
            .px(8.)
            .py(6.)
            .single_line()
            .fill(c(t.background))
            .radius(8.)
            .color(c(t.text))
            .border(1., c(if input.focused { t.accent } else { t.border }))
            .caret(c(t.text), c(t.working).alpha(0.35))
            .on_edit_opt(move |s: &mut State| s.usage.inputs.as_mut()?.get_mut(&model)?.get_mut(i))
            .on_submit(move |s: &mut State, tx: &mut Tx| save_price(s, &submit, false, tx));
        fields = fields.child(
            col()
                .gap(4.)
                .child(label(KINDS[i], 12., 400., t.muted))
                .child(field),
        );
    }
    for (reset, title) in [(false, "Apply"), (true, "Reset")] {
        let model = m.clone();
        fields = fields.child(
            pill(format!("usage-{}-{index}", title.to_lowercase()), title, t)
                .mt(19.)
                .on_press(move |s: &mut State, tx: &mut Tx| save_price(s, &model, reset, tx)),
        );
    }
    col()
        .w_full()
        .gap(8.)
        .py(10.)
        .child(label(m.title(), 13., 600., t.text))
        .child(fields)
}

fn cost(total: &data::Totals) -> String {
    total.priced().map(dollars).unwrap_or_else(|| "—".into())
}

fn models(s: &State, width: f32) -> El {
    let t = &s.theme;
    let u = &s.usage;
    let mut rows = u.summary.models.iter().collect::<Vec<_>>();
    rows.sort_by(|(_, a), (_, b)| {
        b.cost
            .total_cmp(&a.cost)
            .then_with(|| b.fresh().cmp(&a.fresh()))
    });
    if rows.is_empty() {
        return hint(
            if u.hosts().any(|(_, h)| h.activity_pending) {
                "Loading…"
            } else if u.hosts().any(|(_, h)| h.activity_error.is_some()) {
                "Activity is incomplete. Check the connection and refresh."
            } else {
                "No agent usage in this period. Chats started from Saturn count here."
            },
            t,
        );
    }
    let mut table = col().w(width.max(700.)).child(table_row(
        t,
        [
            "Agent",
            "Model",
            "Records",
            "Non-cached + writes",
            "Cache read",
            "Cost",
        ]
        .map(str::to_string),
        true,
    ));
    for (model, total) in &rows {
        table = table.child(sep(t)).child(table_row(
            t,
            [
                model.0.clone(),
                model.1.clone(),
                compact(total.turns as f64),
                compact(total.fresh() as f64),
                compact(total.tokens[2] as f64),
                cost(total),
            ],
            false,
        ));
    }
    let mut pricing = col().w_full().gap(6.).px(14.).py(9.).child(
        button("usage-prices", "Model prices", t)
            .gap(6.)
            .child(icon(
                if u.inputs.is_some() {
                    "chev-d"
                } else {
                    "chev-r"
                },
                12.,
                t.muted,
            ))
            .child(label("Model prices", 13., 400., t.text))
            .child(spring())
            .on_press(prices),
    );
    if let Some(problem) = &u.price_load_error {
        pricing = pricing.child(label(problem, 12., 500., t.error).wrap());
    } else if u.reading_prices.is_some() {
        pricing = pricing.child(hint("Loading model prices…", t));
    }
    if let Some(inputs) = &u.inputs {
        pricing=pricing.child(hint("USD per million tokens. Estimates for known Codex models use standard short-context rates when no cost is reported. Actual charges vary by tier and context. Overrides apply across environments on this device.",t));
        if let Some(message) = &u.price_error {
            pricing = pricing.child(label(message, 12., 400., t.error).wrap());
        }
        for (index, (model, _)) in rows.into_iter().enumerate() {
            if let Some(fields) = inputs.get(model) {
                pricing = pricing.child(price_form(t, model, fields, index));
            }
        }
    }
    group(t)
        .child(row().w_full().scroll_x().child(table))
        .child(sep(t))
        .child(pricing)
}

fn tile(t: &Appearance, name: &str, value: String, sub: Option<String>) -> El {
    let mut item = col()
        .min_w(135.)
        .grow(1.)
        .gap(2.)
        .padding(10.)
        .child(label(name, 12., 400., t.muted))
        .child(label(value, 22., 600., t.text));
    if let Some(note) = sub {
        item = item.child(label(note, 11., 400., t.dim).wrap());
    }
    item
}

fn tiles(s: &State) -> El {
    let t = &s.theme;
    let total = &s.usage.summary.total;
    let line = || {
        row()
            .w_full()
            .flex_wrap()
            .border_sides([0., 0., 1., 0.], c(t.divider))
    };
    let metric = line()
        .child(tile(
            t,
            "API estimate",
            cost(total),
            (total.unpriced > 0)
                .then(|| format!("{} without a price", details::records(total.unpriced))),
        ))
        .child(tile(
            t,
            "Processed tokens",
            compact(total.processed() as f64),
            Some(format!(
                "{} read from cache",
                compact(total.tokens[2] as f64)
            )),
        ))
        .child(tile(
            t,
            "Cache hit",
            total
                .hit()
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "—".into()),
            Some("Share of input tokens".into()),
        ))
        .child(tile(
            t,
            "Cache savings",
            total.saved().map(dollars).unwrap_or_else(|| "—".into()),
            Some(if total.missing > 0 {
                format!(
                    "{} cached tokens without rates",
                    compact(total.missing as f64)
                )
            } else {
                "Compared with full input price".into()
            }),
        ))
        .child(tile(t, "Usage records", compact(total.turns as f64), None));
    let mut kinds = line();
    for (name, tokens) in KINDS.into_iter().zip(total.tokens) {
        kinds = kinds.child(tile(t, name, compact(tokens as f64), None));
    }
    col()
        .w_full()
        .gap(14.)
        .key("usage-totals")
        .role("group")
        .label(details::total_label(total))
        .child(metric)
        .child(kinds)
}

fn meter(s: &State, w: &UsageWindow) -> El {
    let t = &s.theme;
    let left = w
        .resets_at
        .map(|reset| reset.saturating_sub(s.usage.now).max(0));
    let span = [("5h", 5 * HOUR), ("week", 7 * DAY), ("month", 30 * DAY)]
        .into_iter()
        .find(|(prefix, _)| w.label.starts_with(prefix));
    let ahead = span.zip(left).is_some_and(|((_, ms), left)| {
        let elapsed = 1. - left as f64 / ms as f64;
        elapsed > 0.05 && w.used / 100. > elapsed + 0.15
    });
    let (tone, note) = if w.used >= 100. {
        (t.error, "Included allowance used")
    } else if w.used >= 85. {
        (t.error, "Near the limit")
    } else if ahead {
        (t.waiting, "Ahead of pace for this window")
    } else {
        (t.idle, "")
    };
    let mut top = row()
        .w_full()
        .center_y()
        .gap(4.)
        .flex_wrap()
        .child(label(&w.label, 12., 400., t.text))
        .child(spring())
        .child(label(
            format!("{:.0}% used", w.used.round()),
            12.,
            600.,
            t.text,
        ))
        .child(label(
            format!("· {:.0}% left", (100. - w.used).max(0.).round()),
            12.,
            400.,
            t.muted,
        ));
    if let Some(ms) = left {
        let duration = if ms >= DAY {
            format!("{}d {}h", ms / DAY, ms % DAY / HOUR)
        } else if ms >= HOUR {
            format!("{}h {}m", ms / HOUR, ms % HOUR / 60_000)
        } else {
            format!("{}m", ms / 60_000)
        };
        top = top.child(label(format!("· resets in {duration}"), 12., 400., t.dim));
    }
    let mut body = col().w_full().gap(4.).px(14.).py(10.).child(top).child(
        row()
            .w_full()
            .radius(3.)
            .h(6.)
            .fill(c(t.border))
            .role("meter")
            .label(format!("{} · {:.0}% used", w.label, w.used))
            .child(
                el().w_frac((w.used as f32 / 100.).clamp(0., 1.))
                    .h_full()
                    .radius(3.)
                    .fill(c(tone)),
            ),
    );
    if !note.is_empty() {
        body = body.child(label(note, 11., 400., tone));
    }
    body
}

mod details;
mod limits;

fn agents(s: &State, width: f32) -> El {
    let t = &s.theme;
    let u = &s.usage;
    let mut content = col().w_full().gap(18.).child(
        filters()
            .child(Filter::Host.button(s))
            .child(Filter::Agent.button(s))
            .child(
                pill("usage-jump-limits", "Plan limits ↓", t)
                    .on_press(|_: &mut State, tx: &mut Tx| tx.scroll_into_view("usage-limits")),
            ),
    );
    for (i, (_, host)) in u.hosts().enumerate() {
        let error = host.activity_error.as_ref();
        let message = if let Some(problem) = error {
            format!("{} · Activity unavailable · {problem}", host.name)
        } else if host.activity_pending {
            format!(
                "{} · {} activity…",
                host.name,
                if host.spend.is_empty() {
                    "Loading"
                } else {
                    "Refreshing"
                }
            )
        } else {
            continue;
        };
        content = content.child(
            label(
                &message,
                12.,
                500.,
                if error.is_some() { t.waiting } else { t.muted },
            )
            .key(format!("usage-activity-status-{i}"))
            .role("status")
            .label(message)
            .wrap_anywhere(),
        );
    }
    content = content.child(label("Activity", 13., 600., t.text).mt(10.));
    if !u.summary.sessions.is_empty() {
        content = content.child(filters().child(Filter::Session.button(s)));
    }
    let mut period_options = segment(t).flex_wrap();
    for (id, name, value) in [
        ("today", "Today", Period::Today),
        ("24h", "24 hours", Period::Hours),
        ("7", "7 days", Period::Week),
        ("30", "30 days", Period::Month),
        ("90", "90 days", Period::Quarter),
    ] {
        period_options = period_options.child(
            option(format!("usage-period-{id}"), name, u.period == value, t)
                .on_press(move |s: &mut State, tx: &mut Tx| period(s, value, tx)),
        );
    }
    content = content.child(
        filters()
            .child(Filter::Model.button(s))
            .child(period_options),
    );
    let chart = Chart::activity(u);
    let mut metric = segment(t);
    for (name, cost) in [("Tokens", false), ("Cost", true)] {
        metric = metric.child(
            option(
                format!("usage-{}", name.to_lowercase()),
                name,
                u.cost == cost,
                t,
            )
            .on_press(move |s: &mut State| s.usage.cost = cost),
        );
    }
    let title = format!(
        "{} per {}",
        chart.title,
        if u.period.hourly() { "hour" } else { "day" }
    );
    let plot = if u.hosts().any(|(_, h)| h.activity_pending) && u.summary.total.turns == 0 {
        hint("Loading activity…", t)
    } else if u.cost && u.summary.total.priced().is_none() {
        hint("No priced usage in this period.", t)
    } else {
        chart.draw(s, width - 28.)
    };
    let card = group(t)
        .child(
            line()
                .flex_wrap()
                .child(label(title, 13., 600., t.text))
                .child(spring())
                .child(metric),
        )
        .child(sep(t))
        .child(col().w_full().px(14.).py(10.).child(plot));
    let mut body = col().w_full().gap(14.).child(card);
    if u.summary.total.turns > 0 {
        body = body.child(tiles(s)).child(details::breakdown(s));
    }
    body = body.child(models(s, width));
    if u.hosts().any(|(_, h)| h.activity_pending) {
        body = body.opacity(0.6);
    }
    content.child(body).child(limits::limits(s))
}

fn machine(s: &State, host: &Host) -> El {
    let t = &s.theme;
    let mut info = group(t);
    let title = |platform: &str| {
        line()
            .child(label(&host.name, 13., 600., t.text))
            .child(spring())
            .child(hint(platform, t))
    };
    let Some(report) = &host.report else {
        return info
            .child(title(if host.error.is_some() {
                "Offline"
            } else {
                "Loading…"
            }))
            .child(line().child(hint(host.error.as_deref().unwrap_or_default(), t)));
    };
    let m = &report.machine;
    let mut facts = vec![
        ("CPU", format!("{:.0}%", m.cpu)),
        (
            "Memory",
            format!("{} of {}", gb(m.mem_used as f64), gb(m.mem_total as f64)),
        ),
        (
            "Load average · 1 / 5 / 15 min",
            format!("{:.2} / {:.2} / {:.2}", m.load[0], m.load[1], m.load[2]),
        ),
        (
            "Open sessions",
            format!("{} · {} agents", m.sessions, m.agents),
        ),
    ];
    for gpu in &m.gpus {
        let power = gpu
            .power
            .map(|watts| format!(" · {watts:.0} W"))
            .unwrap_or_default();
        facts.push((
            &gpu.name,
            format!(
                "{:.0}% · {} of {}{power}",
                gpu.util,
                gb(gpu.mem_used as f64),
                gb(gpu.mem_total as f64)
            ),
        ));
    }
    if let Some(watts) = m.power {
        facts.push(("Power", format!("{watts:.0} W")));
    }
    info = info.child(title(&m.platform));
    for (k, v) in facts {
        info = info.child(sep(t)).child(
            line()
                .child(label(k, 13., 400., t.text).shrink().wrap())
                .child(spring())
                .child(
                    label(v, 13., 400., t.muted)
                        .align(Align::End)
                        .shrink()
                        .wrap(),
                ),
        );
    }
    info
}

fn cell(width: f32, min: f32) -> f32 {
    let columns = ((width + 14.) / (min + 14.)).floor().max(1.);
    ((width + 14.) / columns - 14.).floor()
}

fn compute(s: &State, width: f32) -> El {
    let u = &s.usage;
    let t = &s.theme;
    let mut spans = segment(t);
    for (id, title, span) in [
        ("1h", "1 hour", Span::Hour),
        ("24h", "24 hours", Span::Day),
        ("7d", "7 days", Span::Week),
    ] {
        spans = spans.child(
            option(format!("usage-span-{id}"), title, u.span == span, t).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.usage.span = span;
                    load(s, false, tx);
                },
            ),
        );
    }
    let mut header = filters().child(spans);
    if u.hosts.len() > 1 {
        let mut machines = segment(t).flex_wrap();
        for (i, (key, host)) in u.hosts.iter().enumerate() {
            let key = key.clone();
            machines = machines.child(
                option(
                    format!("usage-machine-{i}"),
                    &host.name,
                    u.machine == key,
                    t,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.usage.machine = key.clone();
                    load(s, false, tx);
                }),
            );
        }
        header = header.child(machines);
    }
    let mut body = col().w_full().gap(18.).child(header);
    let Some(host) = u.hosts.get(&u.machine) else {
        return body.child(hint("No connected machine.", t));
    };
    body = body.child(machine(s, host).w(cell(width, 320.)));
    if let Some(error) = &host.activity_error {
        return body.child(
            label(
                format!("History unavailable · {error}"),
                12.,
                500.,
                t.waiting,
            )
            .key("usage-history-error")
            .wrap(),
        );
    }
    if host.history.len() < 2 {
        return body.child(hint(
            if u.pending > 0 {
                "Loading…"
            } else {
                "Saturn keeps a reading every minute. Graphs show once there are two."
            },
            t,
        ));
    }
    let size = cell(width, 420.);
    let mut charts = row().w_full().gap(14.).flex_wrap();
    for chart in Chart::compute(u, &host.history) {
        charts = charts.child(
            group(t)
                .w(size)
                .child(
                    line()
                        .child(label(chart.title, 13., 600., t.text))
                        .child(spring())
                        .child(hint(chart.latest(), t)),
                )
                .child(sep(t))
                .child(
                    col()
                        .w_full()
                        .px(14.)
                        .py(10.)
                        .child(chart.draw(s, size - 28.)),
                ),
        );
    }
    body.child(charts)
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.usage.menu.is_some() {
        return false;
    }
    if event.key == Key::Escape {
        s.dispatch("chat", tx);
        return true;
    }
    if s.usage.tab != Tab::Agents
        || s.usage
            .inputs
            .as_ref()
            .is_some_and(|inputs| inputs.values().flatten().any(|field| field.focused))
    {
        return false;
    }
    match &event.key {
        Key::Command(ch) if event.mods.shift && !event.mods.alt => {
            // Shift changes number-row keys to punctuation on many layouts.
            use rune_ui::PhysicalKeyCode::{Digit1, Digit2, Digit3, Digit4};
            let selected = match (tx.physical_key(), ch) {
                (Some(Digit1), _) | (None, '1') => Period::Hours,
                (Some(Digit2), _) | (None, '2') => Period::Week,
                (Some(Digit3), _) | (None, '3') => Period::Month,
                (Some(Digit4), _) | (None, '4') => Period::Quarter,
                _ => return false,
            };
            period(s, selected, tx);
        }
        Key::Text(text) => match text.as_str() {
            "c" | "t" => s.usage.cost = text == "c",
            "l" => {
                tx.scroll_into_view("usage-limits");
                return true;
            }
            _ => return false,
        },
        _ => return false,
    }
    tx.scroll_into_view("usage-activity");
    true
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let padding = (cx.window_width() * 0.025).clamp(16., 36.);
    let width = cx
        .window_layout("usage-page")
        .map_or(cx.window_width() - 270., |r| r[2]);
    let width = (width - 2. * padding).max(140.);
    let contents = match s.usage.tab {
        Tab::Agents => agents(s, width).key("usage-agent-view"),
        Tab::Compute => compute(s, width).key("usage-compute-view"),
    };
    let view = col()
        .key("usage-scroll")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .w_full()
        .h_full()
        .gap(18.)
        .padding(padding)
        .child(header(s))
        .child(contents);
    let mut page = surface(&s.theme)
        .key("usage-page")
        .label("Usage")
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .focusable(true)
        .on_key_preview(key)
        .child(view);
    if let Some(menu) = s.usage.menu {
        page = page.child(menu.menu(s, cx));
    }
    page
}
