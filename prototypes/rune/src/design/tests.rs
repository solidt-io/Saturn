use super::*;
use rune_ui::{Env, Runtime};

fn window() -> Runtime<State> {
    let state = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    let mut rt = Runtime::new(
        state,
        |s, cx| {
            if s.page == "design" {
                render(s, cx)
            } else {
                crate::chat::render(s, cx)
            }
        },
        (1510., 1150.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    for bytes in crate::style::FONTS {
        rt.add_static_font(bytes);
    }
    let (a, b) = crate::style::FAMILIES;
    rt.set_font_families(a, b);
    rt.poll = Some(State::poll);
    rt.update(|s, tx| {
        s.drain(tx);
        s.dispatch("design", tx);
        s.drain(tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.design.draft().unwrap().base.version, 2);
    rt
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..25 {
        rt.frame(0.025);
    }
}

fn click(rt: &mut Runtime<State>, id: &str) {
    let (x, y) = rt.find(id).unwrap_or_else(|| panic!("Missing {id}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn draw(rt: &mut Runtime<State>) {
    let (x, y) = rt.find("design-sketch").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 20., y - 20.);
    rt.pointer_up(x + 40., y + 40.);
    settle(rt);
}

#[test]
fn merge_keeps_disjoint_edits_and_rejects_divergent_changes() {
    let mut base = Document::default();
    base.strokes.push(vec![[3, 4], [5, 6]]);
    let mut local = base.clone();
    local.html = "new".into();
    local.strokes.push(vec![[7, 8], [9, 10]]);
    local.purposes.insert("a".into(), "local".into());
    let mut remote = base.clone();
    remote.version = 3;
    remote.css = "* {color: red}".into();
    remote.strokes.push(vec![[11, 12], [13, 14]]);
    remote.purposes.insert("b".into(), "remote".into());
    let merged = Document::merge(&base, &local, &remote).unwrap();
    assert_eq!(merged.version, 3);
    assert_eq!(merged.html, local.html);
    assert_eq!(merged.css, remote.css);
    assert_eq!(merged.purposes.len(), 2);
    assert!(merged.strokes.starts_with(&remote.strokes));
    assert_eq!(merged.strokes[2], local.strokes[1]);
    remote.html = "different".into();
    assert!(Document::merge(&base, &local, &remote).is_none());
    remote.html.clear();
    local.strokes.clear();
    assert!(Document::merge(&base, &local, &remote).is_none());
}

#[test]
fn drawing_survives_review_and_requires_explicit_save() {
    let mut rt = window();
    draw(&mut rt);
    let point = rt.state.design.editor().unwrap().strokes[0][0];
    assert_eq!(point, [600, 400]);
    click(&mut rt, "design-undo");
    assert!(!rt.state.design.dirty());
    draw(&mut rt);
    click(&mut rt, "design-save");
    assert_eq!(rt.state.design.draft().unwrap().base.version, 3);
    click(&mut rt, "design-proposals");
    assert_eq!(rt.state.design.review.as_ref().unwrap().proposal, Some(1));
    let proposal = rt.state.design.editor().unwrap();
    assert!(proposal.html.text.contains("Open project"));
    assert_eq!(proposal.strokes.len(), 1);
    draw(&mut rt);
    assert_eq!(rt.state.design.editor().unwrap().strokes.len(), 1);
    click(&mut rt, "design-accept");
    let draft = rt.state.design.draft().unwrap();
    assert!(draft.dirty && draft.base.html.contains("New project"));
    assert_eq!(draft.base.version, 3);
    click(&mut rt, "design-save");
    assert_eq!(rt.state.design.draft().unwrap().base.version, 4);
    click(&mut rt, "design-history");
    assert_eq!(rt.state.design.editor().unwrap().version, 3);
    click(&mut rt, "design-accept");
    assert!(rt.state.design.dirty());
    click(&mut rt, "design-reload");
    assert!(rt.state.design.confirm);
    click(&mut rt, "design-discard");
    assert!(
        rt.state
            .design
            .editor()
            .unwrap()
            .html
            .text
            .contains("Open project")
    );
    assert!(!rt.state.design.dirty());
}

#[test]
fn purpose_edits_survive_project_switch_and_remote_css_update() {
    let mut rt = window();
    click(&mut rt, "design-Purpose");
    click(&mut rt, "design-purpose-create");
    rt.paste("abcd");
    settle(&mut rt);
    let draft = rt.state.design.draft().unwrap();
    assert!(draft.dirty);
    assert!(draft.edit.purposes["create"].text.contains("abcd"));
    rt.update(|s, tx| {
        let project = s.design.project.clone();
        let other = s
            .projects
            .iter()
            .find(|p| p.id != project)
            .unwrap()
            .id
            .clone();
        load(s, &other, tx);
        s.drain(tx);
        assert!(!s.design.dirty());
        load(s, &project, tx);
        s.drain(tx);
        let mut next = json!(s.design.draft().unwrap().base);
        next["projectId"] = json!(project);
        next["css"] = json!("* {color: red}");
        s.memory
            .as_mut()
            .unwrap()
            .call("design.save", &next)
            .0
            .unwrap();
        refresh(s);
        s.drain(tx);
    });
    let draft = rt.state.design.draft().unwrap();
    assert!(draft.dirty);
    assert_eq!(draft.base.version, 3);
    assert_eq!(draft.edit.css.text, "* {color: red}");
    assert!(draft.edit.purposes["create"].text.contains("abcd"));
    click(&mut rt, "design-save");
    assert_eq!(rt.state.design.draft().unwrap().base.version, 4);
}

#[test]
fn handoff_saves_the_design_but_leaves_the_message_as_a_draft() {
    fn messages(rt: &mut Runtime<State>) -> Vec<Value> {
        rt.state
            .memory
            .as_mut()
            .unwrap()
            .call("chat.get", &json!({"id":"0"}))
            .0
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .clone()
    }
    let mut rt = window();
    let before = messages(&mut rt);
    draw(&mut rt);
    click(&mut rt, "design-handoff");
    assert_ne!(rt.state.page, "design");
    assert_eq!(rt.state.design.draft().unwrap().base.version, 3);
    assert_eq!(messages(&mut rt), before);
    click(&mut rt, "chat-send");
    let after = messages(&mut rt);
    assert_eq!(after.len(), before.len() + 1);
    assert!(
        after.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("shared revision 3")
    );
}

#[test]
fn source_edits_update_the_native_preview_and_block_conflicting_revisions() {
    fn replace(rt: &mut Runtime<State>, id: &str, body: &str) {
        click(rt, id);
        rt.key(rune_ui::KeyEvent {
            key: rune_ui::Key::Text("a".into()),
            mods: rune_ui::Mods {
                cmd: cfg!(target_os = "macos"),
                ctrl: !cfg!(target_os = "macos"),
                ..Default::default()
            },
        });
        rt.paste(body);
        settle(rt);
    }
    let mut rt = window();
    let html = r#"<header id="greeting">Hello</header>"#;
    replace(&mut rt, "design-html", html);
    let edit = rt.state.design.editor().unwrap();
    assert_eq!(edit.html.text, html);
    assert_eq!(edit.preview.ids, ["greeting"]);
    click(&mut rt, "design-CSS");
    replace(&mut rt, "design-css", "#greeting {color: red}");
    assert_eq!(
        rt.state.design.editor().unwrap().css.text,
        "#greeting {color: red}"
    );
    rt.update(|s, tx| {
        let mut next = json!(s.design.draft().unwrap().base);
        next["projectId"] = json!(s.design.project);
        next["html"] = json!("<p>different edit</p>");
        s.memory
            .as_mut()
            .unwrap()
            .call("design.save", &next)
            .0
            .unwrap();
        refresh(s);
        s.drain(tx);
    });
    let d = &rt.state.design;
    assert!(
        d.error
            .as_deref()
            .is_some_and(|e| e.contains("Conflicting edits"))
    );
    assert_eq!(d.editor().unwrap().html.text, html);
    assert!(d.dirty());
    settle(&mut rt);
    click(&mut rt, "design-use-published");
    let d = &rt.state.design;
    assert!(d.dirty());
    assert_eq!(d.editor().unwrap().html.text, "<p>different edit</p>");
    assert_eq!(d.editor().unwrap().css.text, "#greeting {color: red}");
    assert!(d.draft().unwrap().conflict.is_none());
    assert_eq!(d.draft().unwrap().base.version, 3);
}

#[test]
fn independent_updates_and_publication_keep_undo_and_selection() {
    let base = Document {
        version: 3,
        html: "<p>Å</p>".into(),
        ..Default::default()
    };
    let mut draft = Draft::new(base.clone());
    draft.edit.html.set_selection(5, 5);
    draft.edit.html.paste("land");
    draft.edit.html.set_selection(5, 9);
    draft.dirty = true;
    let mut published = base.clone();
    published.version = 4;
    published.css = "p {color:blue}".into();
    assert!(draft.update(published.clone()));
    assert_eq!(draft.edit.html.text, "<p>Åland</p>");
    assert_eq!((draft.edit.html.anchor, draft.edit.html.focus), (5, 9));
    let mut accepted = draft.edit.document();
    accepted.version += 1;
    draft.saved(accepted);
    assert!(!draft.dirty);
    assert_eq!((draft.edit.html.anchor, draft.edit.html.focus), (5, 9));
    draft.edit.html.undo();
    assert_eq!(draft.edit.html.text, base.html);
    assert_eq!(draft.edit.css.text, published.css);
    assert!(!draft.edit.matches(&draft.base));
}

#[test]
fn a_failed_or_invalid_reload_does_not_destroy_the_original_draft() {
    let mut rt = window();
    draw(&mut rt);
    rt.update(|s, tx| {
        s.memory = None;
        s.sample = false;
        let draft = s.design.editor().unwrap().document();
        let mut bad = draft.clone();
        bad.strokes.push(vec![[1201, 9]]);
        let mut old = draft.clone();
        old.version -= 1;
        for result in [Err("network disconnected".to_owned()), Ok(json!(bad))] {
            reload(s, tx);
            assert!(s.design.confirm);
            reload(s, tx);
            assert!(s.design.busy);
            let answer = s.pending.remove(&s.sequence).unwrap();
            answer(s, result, tx);
            assert!(s.design.dirty());
            assert!(s.design.error.is_some() && !s.design.locked());
            assert_eq!(s.design.editor().unwrap().document(), draft);
        }
        refresh(s);
        let answer = s.pending.remove(&s.sequence).unwrap();
        answer(s, Ok(json!(old)), tx);
        assert!(s.design.error.as_ref().unwrap().contains("older"));
        assert_eq!(s.design.editor().unwrap().document(), draft);
        let project = s.design.project.clone();
        let machine = s.machine(&project).to_string();
        inspect(s, 2);
        let stale = s.pending.remove(&s.sequence).unwrap();
        event(s, "other", "project.removed", &json!({"id":project}), tx);
        assert_eq!(s.design.project, project);
        event(s, &machine, "project.removed", &json!({"id":project}), tx);
        assert_ne!(s.design.project, project);
        stale(s, Ok(json!(draft)), tx);
        assert!(s.design.review.is_none());
        assert!(!s.design.drafts.contains_key(&project));
    });
}

#[test]
fn comparing_and_drafting_feedback_never_publishes_or_sends() {
    fn messages(rt: &mut Runtime<State>) -> Value {
        rt.state
            .memory
            .as_mut()
            .unwrap()
            .call("chat.get", &json!({"id":"0"}))
            .0
            .unwrap()["items"]
            .take()
    }
    let mut rt = window();
    let before = messages(&mut rt);
    click(&mut rt, "design-proposals");
    click(&mut rt, "design-compare");
    assert!(rt.find("design-compare-saved").is_some());
    assert!(rt.find("design-compare-candidate").is_some());
    click(&mut rt, "design-compare-target");
    let reference = rt.state.design.reference.clone().unwrap();
    click(&mut rt, "design-compare-reply");
    assert_ne!(rt.state.page, "design");
    assert_eq!(rt.state.active.as_deref(), Some("0"));
    assert_eq!(messages(&mut rt), before);
    assert_eq!(rt.state.design.draft().unwrap().base.version, 2);
    assert!(!rt.state.design.dirty());
    // Sending here is an explicit test gesture using the in-memory sample.
    click(&mut rt, "chat-send");
    let after = messages(&mut rt);
    let text = after.as_array().unwrap().last().unwrap()["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("proposal #1 based on revision 2"), "{text}");
    assert!(text.contains(&format!("element #{reference}")));
}

#[test]
fn review_never_redirects_feedback_when_the_proposal_thread_is_missing() {
    let mut rt = window();
    click(&mut rt, "design-proposals");
    click(&mut rt, "design-compare");
    rt.update(|s, tx| {
        s.design.proposals[0].session = "unavailable".into();
        compare::reply(s, tx);
    });
    settle(&mut rt);
    assert!(rt.find("design-compare-reply").is_none());
    assert!(rt.find("design-compare-copy").is_some());
    assert_eq!(rt.state.page, "design");
    assert!(!rt.state.design.dirty());
    click(&mut rt, "design-latest");
    click(&mut rt, "design-history");
    click(&mut rt, "design-compare");
    assert!(rt.find("design-compare-saved").is_some());
    assert!(rt.find("design-compare-reply").is_none());
}

fn exported(rt: &mut Runtime<State>, path: &std::path::Path) -> serde_json::Value {
    click(rt, "design-artifacts");
    assert_eq!(rt.file_dialog().unwrap().0, rune_ui::FileDialogKind::Save);
    rt.resolve_file_dialog(Some(path.to_owned())).unwrap();
    settle(rt);
    let html = std::fs::read_to_string(path).unwrap();
    let data = html
        .split_once(r#"<script id="workspace" type="application/json">"#)
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    serde_json::from_str(data).unwrap()
}

#[test]
fn export_cannot_close_the_data_block_or_overwrite_a_local_file() {
    let mut rt = window();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.html");
    let payload = r#"</script><script>window.injected=true</script>&<p>'""#;
    let draft = rt.state.design.draft_mut().unwrap();
    draft.edit.html.text = payload.into();
    draft.dirty = true;
    let review = exported(&mut rt, &path);
    assert_eq!(review["variants"][1]["doc"]["html"], payload);
    assert_eq!(review["format"], "saturn.artifacts.v1");
    assert!(review.get("session").is_none());
    let html = std::fs::read_to_string(&path).unwrap();
    assert!(!html.contains(payload));
    std::fs::write(&path, "keep").unwrap();
    click(&mut rt, "design-artifacts");
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    settle(&mut rt);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "keep");
    assert!(rt.state.error.is_some());
    assert!(rt.state.design.dirty());
}

#[test]
fn local_variant_roundtrip_checks_origin_and_never_publishes_or_accepts() {
    let mut rt = window();
    let dir = tempfile::tempdir().unwrap();
    click(&mut rt, "design-proposals");
    let review = exported(&mut rt, &dir.path().join("review.html"));
    assert_eq!(review["variants"][1]["title"], "Proposal #1");
    click(&mut rt, "design-latest");
    let path = dir.path().join("variant.json");
    let mut variant = json!({"format":"saturn.variant.v1", "origin":review["origin"],"doc":review["variants"][1]["doc"]});
    let save = |item: &Value| std::fs::write(&path, serde_json::to_vec(item).unwrap()).unwrap();
    let open = |rt: &mut Runtime<State>| {
        click(rt, "design-variant");
        assert_eq!(rt.file_dialog().unwrap().0, rune_ui::FileDialogKind::Open);
        rt.state.design.epoch += 1; // conditional refresh while the picker is open
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        settle(rt);
    };
    variant["origin"] = json!("another-workspace");
    save(&variant);
    open(&mut rt);
    assert!(rt.state.error.take().unwrap().contains("differs"));
    assert!(!rt.state.design.dirty());
    variant["origin"] = review["origin"].clone();
    variant["doc"]["version"] = json!(4);
    save(&variant);
    open(&mut rt);
    assert!(rt.state.error.take().unwrap().contains("differs"));
    variant["doc"]["version"] = json!(2);
    save(&variant);
    open(&mut rt);
    let draft = rt.state.design.draft().unwrap();
    assert!(draft.dirty && draft.proposal.is_none());
    assert_eq!(draft.base.version, 2);
    assert!(draft.edit.html.text.contains("Open project"));
    assert!(draft.base.html.contains("New project"));
    assert_eq!(rt.state.design.proposals.len(), 1);
}

#[test]
#[ignore = "requires Node, Playwright and a sandboxed Chromium executable"]
fn browser_variant_roundtrip() {
    let mut rt = window();
    let dir = tempfile::tempdir().unwrap();
    let html = dir.path().join("review.html");
    let variant = dir.path().join("variant.json");
    click(&mut rt, "design-proposals");
    let original = exported(&mut rt, &html);
    click(&mut rt, "design-latest");
    let status = std::process::Command::new("node")
        .args([
            "--test",
            "--test-name-pattern=Native",
            "../artifacts/test.mjs",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("SATURN_ARTIFACT_REVIEW", &html)
        .env("SATURN_ARTIFACT_VARIANT", &variant)
        .status()
        .unwrap();
    assert!(status.success());
    click(&mut rt, "design-variant");
    rt.resolve_file_dialog(Some(variant)).unwrap();
    settle(&mut rt);
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    let draft = rt.state.design.draft().unwrap();
    assert!(draft.dirty && draft.proposal.is_none());
    assert_eq!(draft.base.version, 2);
    assert!(draft.base.html.contains("New project"));
    assert!(draft.edit.html.text.contains("Select a project"));
    let edited = serde_json::to_value(draft.edit.document()).unwrap();
    for field in ["css", "strokes", "purposes"] {
        assert_eq!(edited[field], original["variants"][1]["doc"][field]);
    }
    assert_eq!(rt.state.design.proposals.len(), 1);
}
