//! Area charts use Rune's vector paths. Each contiguous run is painted
//! separately so an unreported interval remains a gap.
use super::*;
use crate::style::{c, label};
use rune_ui::{Align, El, Key, LineCap, Path, Shape, col, el};
use std::rc::Rc;

const LEFT: f32 = 48.;
const TOP: f32 = 6.;
const HEIGHT: f32 = 120.;
const BOTTOM: f32 = TOP + HEIGHT;

pub(super) fn compact(n: f64) -> String {
    if n < 1000. {
        format!("{n:.0}")
    } else if n < 10000. {
        let v = n.round() as u64;
        format!("{},{:03}", v / 1000, v % 1000)
    } else if n < 1e5 {
        format!("{:.1}K", n / 1e3)
    } else if n < 1e6 {
        format!("{:.0}K", n / 1e3)
    } else if n < 1e8 {
        format!("{:.1}M", n / 1e6)
    } else if n < 1e9 {
        format!("{:.0}M", n / 1e6)
    } else {
        format!("{:.1}B", n / 1e9)
    }
}
pub(super) fn dollars(n: f64) -> String {
    if n > 0. && n < 1. {
        format!("${n:.3}")
    } else {
        format!("${n:.2}")
    }
}
pub(super) fn gb(n: f64) -> String {
    format!("{:.1} GB", n / (1u64 << 30) as f64)
}

#[derive(Clone, Copy)]
enum Unit {
    Tokens,
    Cost,
    Percent,
    Memory,
    Power,
}
impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Self::Tokens => compact(value),
            Self::Cost => dollars(value),
            Self::Percent => format!("{value:.0}%"),
            Self::Memory => gb(value),
            Self::Power => format!("{value:.0} W"),
        }
    }
}

struct Point {
    x: f32,
    y: Option<f64>,
    tip: String,
}
pub(super) struct Chart {
    pub key: &'static str,
    pub title: &'static str,
    points: Vec<Point>,
    unit: Unit,
    maximum: Option<f64>,
    dates: Option<(i64, Span)>,
}
fn nice_max(v: f64) -> f64 {
    if v <= 0. {
        return 1.;
    }
    let unit = 10f64.powf(v.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|n| n * unit)
        .find(|n| *n >= v)
        .unwrap_or(v)
}

impl Chart {
    pub(super) fn activity(u: &Usage) -> Self {
        let start = u.period.start(u.now);
        let buckets = &u.summary.buckets;
        let points = buckets
            .iter()
            .enumerate()
            .map(|(i, (tokens, cost))| {
                let date = u.period.bucket(start, i);
                let tip = if u.period.hourly() {
                    format!(
                        "{}–{}",
                        date.format("%H:%M"),
                        u.period.bucket(start, i + 1).format("%H:%M")
                    )
                } else {
                    date.format("%a %-d %b").to_string()
                };
                Point {
                    x: i as f32 / buckets.len().saturating_sub(1).max(1) as f32,
                    y: if u.cost && u.summary.costs_missing.contains(&i) {
                        None
                    } else {
                        Some(if u.cost { *cost } else { *tokens as f64 })
                    },
                    tip,
                }
            })
            .collect();
        Self {
            key: "usage-activity",
            title: if u.cost {
                "Estimated cost"
            } else {
                "Processed tokens"
            },
            unit: if u.cost { Unit::Cost } else { Unit::Tokens },
            points,
            maximum: None,
            dates: None,
        }
    }

    pub(super) fn compute(u: &Usage, samples: &[Sample]) -> Vec<Self> {
        let from = u.now - u.span.millis();
        let series = |key, title, unit, maximum, read: fn(&Sample) -> Option<f64>| Self {
            key,
            title,
            unit,
            maximum,
            dates: Some((from, u.span)),
            points: samples
                .iter()
                .map(|m| Point {
                    x: ((m.at - from) as f32 / u.span.millis() as f32).clamp(0., 1.),
                    y: read(m),
                    tip: data::local(m.at)
                        .format(if u.span == Span::Week {
                            "%a %-d %b %H:%M"
                        } else {
                            "%H:%M"
                        })
                        .to_string(),
                })
                .collect(),
        };
        let mem = samples
            .iter()
            .map(|m| m.mem_total)
            .max()
            .filter(|n| *n > 0)
            .map(|n| n as f64);
        let mut charts = vec![
            series("usage-cpu", "CPU", Unit::Percent, Some(100.), |s| {
                Some(s.cpu)
            }),
            series("usage-memory", "Memory", Unit::Memory, mem, |s| {
                Some(s.mem_used as f64)
            }),
        ];
        let has =
            |read: fn(&Sample) -> Option<f64>| samples.iter().filter_map(read).take(2).count() > 1;
        if has(|s| s.gpu) {
            charts.push(series("usage-gpu", "GPU", Unit::Percent, Some(100.), |s| {
                s.gpu
            }));
        }
        if has(|s| s.power) {
            charts.push(series("usage-power", "Power", Unit::Power, None, |s| {
                s.power
            }));
        } else if has(|s| s.gpu_power) {
            charts.push(series(
                "usage-gpu-power",
                "GPU power",
                Unit::Power,
                None,
                |s| s.gpu_power,
            ));
        }
        charts
    }

    fn peak(&self) -> f64 {
        self.points.iter().filter_map(|p| p.y).fold(0., f64::max)
    }

    pub(super) fn latest(&self) -> String {
        let now = self
            .points
            .iter()
            .rev()
            .find_map(|p| p.y)
            .unwrap_or_default();
        format!(
            "now {} · peak {}",
            self.unit.format(now),
            self.unit.format(self.peak())
        )
    }

    fn tick(&self, x: f32, u: &Usage) -> String {
        if let Some((from, span)) = self.dates {
            data::local(from + (x * span.millis() as f32) as i64)
                .format(if span == Span::Week { "%a" } else { "%H:%M" })
                .to_string()
        } else {
            let at = (x * self.points.len().saturating_sub(1) as f32).round() as usize;
            u.period
                .bucket(u.period.start(u.now), at)
                .format(if u.period.hourly() {
                    "%-H"
                } else if u.period == Period::Week {
                    "%a"
                } else {
                    "%-d"
                })
                .to_string()
        }
    }

    pub(super) fn draw(&self, s: &State, width: f32) -> El {
        let t = &s.theme;
        let u = &s.usage;
        let width = width.max(100.);
        let max = self.maximum.unwrap_or_else(|| nice_max(self.peak()));
        let sx = |fraction: f32| LEFT + fraction * (width - LEFT - 4.);
        let sy = |value: f64| BOTTOM - (value / max).clamp(0., 1.) as f32 * HEIGHT;
        let key = self.key;
        let mut plot = el()
            .key(key)
            .role("img")
            .label(self.title)
            .w_full()
            .h(BOTTOM + 20.)
            .focusable(true)
            .hit();
        let mut shape = Shape::new();
        for v in [0., max / 2., max] {
            let y = sy(v);
            shape = shape.line([LEFT, y], [width, y], 1., LineCap::Butt, c(t.divider));
            let value = if matches!(self.unit, Unit::Memory) {
                format!("{:.0} GB", v / (1u64 << 30) as f64)
            } else {
                self.unit.format(v)
            };
            plot = plot.child(
                label(value, 10., 400., t.dim)
                    .align(Align::End)
                    .w(LEFT - 6.)
                    .pin(Some(0.), Some(y - 7.), None, None),
            );
        }
        let ticks = ((width / 120.) as i32).clamp(2, 6);
        for i in 0..ticks {
            let x = (i as f32 + 0.5) / ticks as f32;
            plot = plot.child(
                label(self.tick(x, u), 10., 400., t.dim)
                    .align(Align::Center)
                    .w(52.)
                    .pin(Some(sx(x) - 26.), Some(BOTTOM + 3.), None, None),
            );
        }
        for series in self
            .points
            .split(|point| point.y.is_none())
            .filter(|r| !r.is_empty())
        {
            let to_point = |p: &Point| [sx(p.x), sy(p.y.unwrap_or_default())];
            let line = series
                .iter()
                .skip(1)
                .fold(Path::new().move_to(to_point(&series[0])), |line, p| {
                    line.line_to(to_point(p))
                });
            let area = line
                .clone()
                .line_to([sx(series[series.len() - 1].x), BOTTOM])
                .line_to([sx(series[0].x), BOTTOM])
                .close();
            shape = shape.fill_path(&area, c(t.working).alpha(0.1)).stroke_path(
                &line,
                2.,
                LineCap::Round,
                c(t.working),
            );
        }
        if let Some((focus, index)) = u.hover
            && focus == key
            && let Some(p) = self.points.get(index)
            && let Some(value) = p.y
        {
            let x = sx(p.x);
            let y = sy(value);
            shape = shape.line([x, TOP], [x, BOTTOM], 1., LineCap::Butt, c(t.border));
            plot = plot
                .child(
                    el().size(9., 9.)
                        .radius(4.5)
                        .fill(c(t.working))
                        .border(2., c(t.elevated))
                        .pin(Some(x - 4.5), Some(y - 4.5), None, None),
                )
                .child(
                    col()
                        .key("usage-tooltip")
                        .padding(7.)
                        .radius(6.)
                        .border(1., c(t.border))
                        .fill(c(t.button))
                        .child(label(self.unit.format(value), 12., 600., t.text))
                        .child(label(&p.tip, 11., 400., t.muted))
                        .pin(
                            Some((x - 46.).clamp(0., (width - 108.).max(0.))),
                            Some(-48.),
                            None,
                            None,
                        ),
                );
        }
        let xs = Rc::new(
            self.points
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.y.map(|_| (i, sx(p.x))))
                .collect::<Vec<_>>(),
        );
        let next = xs.clone();
        let leave = move |s: &mut State, active: bool, _: &mut Tx| {
            if !active && s.usage.hover.is_some_and(|(focus, _)| focus == key) {
                s.usage.hover = None;
            }
        };
        plot.shape(shape)
            .on_pointer_move_local(move |s: &mut State, e, _| {
                let dist = |x: f32| (e.x - x).abs();
                s.usage.hover = xs
                    .iter()
                    .min_by(|a, b| dist(a.1).total_cmp(&dist(b.1)))
                    .map(|(i, _)| (key, *i));
            })
            .on_hover_change(leave)
            .on_focus_change(leave)
            .on_key(move |s: &mut State, e, _| {
                if !matches!(e.key, Key::Left | Key::Right) || next.is_empty() {
                    return false;
                }
                let at = next
                    .iter()
                    .position(|(i, _)| s.usage.hover == Some((key, *i)))
                    .unwrap_or(next.len() - 1);
                let idx = if e.key == Key::Left {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(next.len() - 1)
                };
                s.usage.hover = Some((key, next[idx].0));
                true
            })
    }
}
