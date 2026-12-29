use super::*;

fn say(id: &str) -> Entry<'_> {
    Entry {
        id,
        kind: Kind::Message,
    }
}

fn think(id: &str) -> Entry<'_> {
    Entry {
        id,
        kind: Kind::Reasoning {
            empty: id == "empty",
        },
    }
}

fn tool<'a>(id: &'a str, status: Status) -> Entry<'a> {
    call(id, "Bash", None, status)
}

fn call<'a>(id: &'a str, name: &'a str, output: Option<&'a str>, status: Status) -> Entry<'a> {
    Entry {
        id,
        kind: Kind::Tool {
            name,
            output,
            status,
            started_at: None,
            ended_at: None,
        },
    }
}

fn shape(items: &[Entry<'_>], display: Display<'_>) -> Vec<String> {
    chat_rows(items, display, |id| id == "t")
        .into_iter()
        .map(|row| match row {
            Row::Item(i) => items[i].id.to_string(),
            Row::Work { parts, .. } => format!(
                "[{}]",
                parts
                    .iter()
                    .map(|&i| items[i].id)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        })
        .collect()
}

#[test]
fn reserve_receipts_before_assigning_the_remaining_children_in_order() {
    let items = [
        call("a", "mcp_saturn_delegate", None, Status::Done),
        call("b", "mcp_saturn_delegate", None, Status::Error),
        call(
            "c",
            "mcp__saturn__delegate",
            Some("Started task T1 with codex."),
            Status::Done,
        ),
        call("d", "saturn.delegate", None, Status::Done),
        call("e", "Shell", None, Status::Done),
    ];
    assert_eq!(
        delegations(&items, &["T0", "T1", "T2"]),
        HashMap::from([("c", "T1"), ("a", "T0"), ("d", "T2")])
    );
}

#[test]
fn only_known_delegate_receipts_can_refer_to_existing_children_once() {
    let items = [
        call(
            "a",
            "Shell",
            Some("Started task T1 with claude."),
            Status::Done,
        ),
        call(
            "b",
            "mcp__saturn__delegate",
            Some("Started task T1/relative"),
            Status::Done,
        ),
        call(
            "c",
            "saturn.delegate",
            Some("Started task unknown"),
            Status::Done,
        ),
        call(
            "d",
            "saturn.delegate",
            Some("Started task task-2_3 with codex."),
            Status::Running,
        ),
        call(
            "e",
            "saturn.delegate",
            Some("Started task task-2_3 with codex."),
            Status::Done,
        ),
        call(
            "f",
            "mcp_saturn_delegate",
            Some("Started task ../T1"),
            Status::Done,
        ),
    ];
    assert_eq!(
        delegations(&items, &["T1", "task-2_3"]),
        HashMap::from([("d", "task-2_3")])
    );
    assert!(delegations(&items, &[]).is_empty());
}

#[test]
fn batches_the_work_between_two_messages() {
    let items = [
        say("a"),
        think("r"),
        tool("1", Status::Done),
        tool("2", Status::Error),
        say("b"),
        tool("3", Status::Done),
        say("c"),
    ];
    assert_eq!(
        shape(&items, Display::default()),
        ["a", "[r,1,2]", "b", "[3]", "c"]
    );
}

#[test]
fn cards_lone_thoughts_and_visibility_preferences_split_the_work() {
    let normal = Display::default();
    let t1 = tool("1", Status::Done);
    let t2 = tool("2", Status::Error);
    let task = tool("t", Status::Done);
    assert_eq!(shape(&[t1, task, t2], normal), ["[1]", "t", "[2]"]);
    assert_eq!(
        shape(&[think("r"), say("a"), think("empty")], normal),
        ["r", "a"]
    );
    assert_eq!(
        shape(
            &[think("empty")],
            Display {
                live: Some("empty"),
                ..normal
            }
        ),
        ["empty"]
    );
    assert_eq!(
        shape(
            &[t1, think("r"), t2],
            Display {
                reasoning: Visibility::Expanded,
                ..normal
            }
        ),
        ["[1]", "r", "[2]"]
    );
    assert_eq!(
        shape(
            &[t1, t2, task],
            Display {
                tools: Visibility::Hidden,
                ..normal
            }
        ),
        ["2", "t"]
    );
    let hidden = Display {
        tools: "hidden".into(),
        reasoning: "hidden".into(),
        live: Some("empty"),
    };
    assert_eq!(
        shape(
            &[think("r"), t1, tool("3", Status::Running), think("empty")],
            hidden
        ),
        ["3", "empty"]
    );
}

#[test]
fn keeps_a_batch_key_while_it_grows() {
    let key = |items: &[Entry<'_>]| {
        chat_rows(
            items,
            Display {
                live: Some("empty"),
                ..Display::default()
            },
            |_| false,
        )[0]
        .key(items)
    };
    assert_eq!(
        key(&[think("empty"), tool("1", Status::Running)]),
        key(&[tool("1", Status::Done), tool("2", Status::Running)])
    );
}

fn timed(id: &str, status: Status, start: i64, end: i64) -> Entry<'_> {
    let mut entry = tool(id, status);
    if let Kind::Tool {
        started_at,
        ended_at,
        ..
    } = &mut entry.kind
    {
        *started_at = Some(start);
        *ended_at = Some(end);
    }
    entry
}

#[test]
fn sums_a_batch_using_wall_time_and_preserves_untimed_histories() {
    let summary = work_summary([
        timed("1", Status::Done, 1000, 2000),
        think("r"),
        timed("2", Status::Error, 3000, 400_000),
    ]);
    assert_eq!(
        summary,
        WorkSummary {
            steps: 2,
            failed: 1,
            ms: Some(399_000)
        }
    );
    assert_eq!(
        summary.label(),
        ("Worked for 6m 39s".to_owned(), "2 steps".to_owned())
    );
    assert_eq!(
        work_summary([tool("1", Status::Done)]).label(),
        ("Worked".to_owned(), "1 step".to_owned())
    );
    assert_eq!(
        work_summary([timed("1", Status::Done, 2000, 1000)]).ms,
        Some(0)
    );
    assert_eq!(
        work_summary([
            timed("1", Status::Done, 0, 3_720_100),
            timed("2", Status::Done, 5, 50)
        ])
        .label()
        .0,
        "Worked for 1h 2m"
    );
}

#[test]
fn borrows_wire_items_preserving_flattened_timestamps() {
    let item: ChatItem = serde_json::from_str(
        r#"{"kind":"tool","id":"a","name":"Read","status":"done","startedAt":600,"endedAt":1500}"#,
    )
    .unwrap();
    let entry = Entry::from(&item);
    assert_eq!(entry.id, "a");
    assert_eq!(work_summary([entry]).ms, Some(900));
}
