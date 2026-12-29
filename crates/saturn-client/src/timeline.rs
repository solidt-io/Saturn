//! Borrowed conversation layout shared by renderer hosts. Positions refer
//! to the original snapshot, including rows suppressed by user preferences.
//! Output never includes copied message or tool bodies.
use crate::ChatItem;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Running,
    Done,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind<'a> {
    Message,
    Reasoning {
        empty: bool,
    },
    Tool {
        name: &'a str,
        output: Option<&'a str>,
        status: Status,
        started_at: Option<i64>,
        ended_at: Option<i64>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry<'a> {
    pub id: &'a str,
    pub kind: Kind<'a>,
}

impl<'a> From<&'a ChatItem> for Entry<'a> {
    fn from(item: &'a ChatItem) -> Self {
        let kind = match item.kind.as_str() {
            "reasoning" => Kind::Reasoning {
                empty: item.content().is_empty(),
            },
            "tool" => Kind::Tool {
                name: item.name.as_deref().unwrap_or_default(),
                output: item.output.as_deref(),
                status: match item.status.as_deref() {
                    Some("done") => Status::Done,
                    Some("error") => Status::Error,
                    _ => Status::Running,
                },
                started_at: item.fields.get("startedAt").and_then(|v| v.as_i64()),
                ended_at: item.fields.get("endedAt").and_then(|v| v.as_i64()),
            },
            _ => Kind::Message,
        };
        Self { id: &item.id, kind }
    }
}

fn delegate(name: &str) -> bool {
    matches!(
        name,
        "mcp__saturn__delegate" | "saturn.delegate" | "mcp_saturn_delegate" | "mcp_saturn.delegate"
    )
}

fn receipt(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("Started task ")?;
    let id = rest
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')))
        .next()?;
    (!id.is_empty() && !rest[id.len()..].starts_with(['/', '\\'])).then_some(id)
}

/// Relate tool IDs to *known children of this parent on this host*. Supply
/// their unqualified IDs in creation order, including settled children. A
/// server receipt reserves its child before an agent with missing output can
/// claim it. Never assign an unrelated child to an unknown explicit receipt.
pub fn delegations<'a>(items: &[Entry<'a>], children: &[&'a str]) -> HashMap<&'a str, &'a str> {
    if children.is_empty() {
        return HashMap::new();
    }
    let mut remaining = children.iter().copied().collect::<HashSet<_>>();
    let mut result = HashMap::new();
    let mut missing = Vec::new();
    for entry in items {
        let Kind::Tool {
            name,
            output,
            status,
            ..
        } = entry.kind
        else {
            continue;
        };
        if !delegate(name) {
            continue;
        }
        if let Some(id) = output.and_then(receipt) {
            if let Some(child) = remaining.take(id) {
                result.insert(entry.id, child);
            }
        } else if status != Status::Error
            && !output.is_some_and(|text| text.contains("Started task "))
        {
            missing.push(entry.id);
        }
    }
    let rest = children.iter().copied().filter(|id| remaining.remove(*id));
    result.extend(missing.into_iter().zip(rest));
    result
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Visibility {
    Hidden,
    #[default]
    Collapsed,
    Expanded,
}

impl From<&str> for Visibility {
    fn from(name: &str) -> Self {
        match name {
            "hidden" => Self::Hidden,
            "expanded" => Self::Expanded,
            _ => Self::Collapsed,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Display<'a> {
    pub tools: Visibility,
    pub reasoning: Visibility,
    pub live: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WorkSummary {
    pub steps: usize,
    pub failed: usize,
    /// Span of the whole batch. Parallel calls are not added together.
    pub ms: Option<u64>,
}

impl WorkSummary {
    /// The original renderer's labels, including its rounding and units.
    pub fn label(self) -> (String, String) {
        let title = self.ms.map_or_else(
            || "Worked".to_owned(),
            |ms| {
                let s = (ms.saturating_add(500) / 1000).max(1);
                let time = if s < 60 {
                    format!("{s}s")
                } else if s < 3600 {
                    format!("{}m {}s", s / 60, s % 60)
                } else {
                    format!("{}h {}m", s / 3600, s / 60 % 60)
                };
                format!("Worked for {time}")
            },
        );
        (
            title,
            format!(
                "{} step{}",
                self.steps,
                if self.steps == 1 { "" } else { "s" }
            ),
        )
    }
}

pub fn work_summary<'a>(entries: impl IntoIterator<Item = Entry<'a>>) -> WorkSummary {
    let mut result = WorkSummary::default();
    let (mut first, mut last) = (None::<i64>, None::<i64>);
    for item in entries {
        let Kind::Tool {
            status,
            started_at,
            ended_at,
            ..
        } = item.kind
        else {
            continue;
        };
        result.steps += 1;
        result.failed += usize::from(status == Status::Error);
        if let Some(start) = started_at {
            first = Some(first.map_or(start, |a| a.min(start)));
        }
        if let Some(end) = ended_at {
            last = Some(last.map_or(end, |a| a.max(end)));
        }
    }
    result.ms = first.zip(last).map(|(a, b)| b.max(a).abs_diff(a));
    result
}

/// A stable row survives preceding reasoning, appended calls, missing timing
/// data and updates to live tool output. Use the first tool as the work key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Row {
    Item(usize),
    Work {
        tool: usize,
        parts: Vec<usize>,
        summary: WorkSummary,
    },
}

impl Row {
    pub fn key(&self, items: &[Entry<'_>]) -> String {
        match self {
            Self::Item(i) => items[*i].id.to_owned(),
            Self::Work { tool, .. } => format!("work:{}", items[*tool].id),
        }
    }
}

fn flush(entries: &[Entry<'_>], batch: &mut Vec<usize>, out: &mut Vec<Row>) {
    if let Some(&tool) = batch
        .iter()
        .find(|&&i| matches!(entries[i].kind, Kind::Tool { .. }))
    {
        let parts = std::mem::take(batch);
        let summary = work_summary(parts.iter().map(|&i| entries[i]));
        out.push(Row::Work {
            tool,
            parts,
            summary,
        });
    } else {
        out.extend(batch.drain(..).map(Row::Item));
    }
}

/// A child card, user prompt, notice, reply or explicitly expanded thought
/// ends a work batch. Hidden successful tools never hide errors or live work.
pub fn chat_rows(
    items: &[Entry<'_>],
    display: Display<'_>,
    is_card: impl Fn(&str) -> bool,
) -> Vec<Row> {
    let mut out = Vec::new();
    let mut batch = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let group = match item.kind {
            Kind::Tool { .. } if is_card(item.id) => false,
            Kind::Tool {
                status: Status::Done,
                ..
            } if display.tools == Visibility::Hidden => continue,
            Kind::Tool { .. } => true,
            Kind::Reasoning { empty }
                if Some(item.id) != display.live
                    && (empty || display.reasoning == Visibility::Hidden) =>
            {
                continue;
            }
            Kind::Reasoning { .. } => display.reasoning != Visibility::Expanded,
            Kind::Message => false,
        };
        if group && display.tools != Visibility::Hidden {
            batch.push(i);
        } else {
            flush(items, &mut batch, &mut out);
            out.push(Row::Item(i));
        }
    }
    flush(items, &mut batch, &mut out);
    out
}

#[cfg(test)]
mod tests;
