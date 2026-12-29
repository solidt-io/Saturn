use super::*;

const BUNDLED: &str = include_str!("../../../../packages/rune/orchestration/workflows.rn");
const EXTENSION: &str = include_str!("../../../../examples/rune/extensions/team-lint/workflows.rn");

fn package(name: &str, code: &str, grants: &[&str]) -> Source {
    Source {
        package: name.into(),
        identity: format!("uid.{name}"),
        file: format!("{name}/workflows.rn"),
        version: "1.0.0".into(),
        code: code.into(),
        grants: grants.iter().map(|s| (*s).into()).collect(),
    }
}

fn base() -> Source {
    package(
        "orchestration",
        BUNDLED,
        &["workflows.define", "agents.delegate", "tests.run"],
    )
}

fn edit() -> Source {
    package("team-lint", EXTENSION, &["workflows.extend", "tests.run"])
}

fn order(plan: &Workflow) -> Vec<&str> {
    plan.steps.iter().map(|step| step.id.as_str()).collect()
}

#[test]
fn public_extension_survives_upgrades_and_does_not_mutate_a_running_plan() -> Result<()> {
    let running = compose(&[base()])?.remove(0);
    let edited = compose(&[edit(), base()])?.remove(0);
    assert_eq!(order(&edited), ["implement", "review", "team.lint", "test"]);
    let lint = &edited.steps[2];
    assert_eq!(lint.source.package, "team-lint");
    assert_eq!(lint.source.line, 5);
    assert_eq!(lint.handler()?, Handler::Suite("lint"));
    let mut upgraded = base();
    upgraded.version = "1.1.0".into();
    upgraded.code = upgraded.code.replace(
        "flow.optional(\"review\");",
        "flow.optional(\"review\");\n    flow.step(\"extra\", \"checks.extra\");",
    );
    let next = compose(&[upgraded.clone(), edit()])?.remove(0);
    assert_eq!(
        order(&next),
        ["implement", "review", "team.lint", "test", "extra"]
    );
    assert_eq!(next.steps[0].source.version, "1.1.0");
    let mut broken = upgraded;
    broken.code = broken.code.replace("\"test\"", "\"new-test\"");
    let error = compose(&[broken.clone(), edit()]).unwrap_err().to_string();
    assert!(
        error.contains("team-lint/workflows.rn:4") && error.contains("Missing step test"),
        "{error}"
    );
    assert_eq!(
        order(&compose(&[broken])?[0]),
        ["implement", "new-test", "review", "extra"]
    );
    assert_eq!(order(&running), ["implement", "test", "review"]);
    Ok(())
}

fn extension(ops: &str) -> Source {
    let mut ext = edit();
    ext.code = format!(
        r#"pub fn setup() {{
        let flow = workflows::extend("saturn.implement");
        {ops}
    }}"#
    );
    ext
}

#[test]
fn rejects_missing_steps_handlers_dependencies_and_unsafe_replacements() {
    for (ops, reason) in [
        (
            r#"flow.move_before("test", "implement");"#,
            "requires implement",
        ),
        (
            r#"flow.requires("implement", "review");"#,
            "requires review",
        ),
        (
            r#"flow.insert_after("review", "test", "checks.lint");"#,
            "Duplicate step",
        ),
        (
            r#"flow.insert_before("removed", "team.lint", "checks.lint");"#,
            "Missing step removed",
        ),
        (
            r#"flow.step("extra", "shell.run");"#,
            "Unknown workflow action",
        ),
        (r#"flow.disable("implement");"#, "Cannot disable required"),
        (
            r#"flow.optional("implement");"#,
            "cannot make a required step optional",
        ),
        (
            r#"flow.move_after("review", "review");"#,
            "relative to itself",
        ),
        (
            r#"flow.replace("review", "tests.first");"#,
            "Incompatible replacement",
        ),
        (
            r#"flow.replace("test", "checks.lint"); flow.replace("test", "checks.other");"#,
            "Competing replacements",
        ),
        (
            r#"flow.configure("test", "shell", "touch file");"#,
            "Unsupported",
        ),
        (
            r#"flow.configure("review", "agent", "a");"#,
            "Missing agents.delegate",
        ),
    ] {
        let err = compose(&[base(), extension(ops)]).unwrap_err().to_string();
        assert!(
            err.contains(reason) && err.contains("workflows.rn:3"),
            "{ops}: {err}"
        );
    }
}

#[test]
fn applications_can_replace_a_test_and_define_and_edit_their_own_workflows() -> Result<()> {
    let mut extra = extension(
        r#"
        flow.replace("test", "checks.mysuite");
        flow.configure("implement", "model", "v2");
        flow.configure("review", "instructions", "Look for SQL consistency");
        flow.insert_after("implement", "post", "checks.integration");
        flow.move_after("post", "test");
        flow.disable("review");
    "#,
    );
    extra.grants.push("agents.delegate".into());
    let mut custom = base();
    custom.code = custom.code.replace("saturn.implement", "company.flow");
    extra.code = extra.code.replace("saturn.implement", "company.flow");
    let plan = compose(&[custom, extra])?.remove(0);
    assert_eq!(plan.id, "company.flow");
    assert_eq!(order(&plan), ["implement", "test", "post"]);
    assert_eq!(plan.steps[0].options["model"], "v2");
    assert_eq!(plan.steps[1].action, "checks.mysuite");
    assert_eq!(plan.steps[1].requires, ["implement"]);
    Ok(())
}

#[test]
fn grants_are_bound_to_installed_packages_not_names_and_rechecked_when_running() -> Result<()> {
    let mut edited = edit();
    let mut default = base();
    let plan = compose(&[default.clone(), edited.clone()])?.remove(0);
    let step = &plan.steps[2];
    let check =
        |base: &Source, extra: &Source| plan.authorize(step, &[base.clone(), extra.clone()]);
    check(&default, &edited)?;
    edited.grants.retain(|g| g != "tests.run");
    assert!(check(&default, &edited).is_err());
    assert!(compose(&[default.clone(), edited]).is_err());
    edited = edit();
    edited.identity = "other".into();
    assert!(check(&default, &edited).is_err());
    assert!(
        plan.authorize(step, std::slice::from_ref(&default))
            .is_err()
    );
    default.grants.retain(|g| g != "workflows.define");
    assert!(check(&default, &edit()).is_err());
    assert!(compose(&[default]).is_err());
    Ok(())
}

#[test]
fn bounded_registration_no_file_imports_no_side_effects_and_real_source_lines() -> Result<()> {
    for src in [
        "pub fn setup() { loop {} }",
        "pub fn setup() { panic!(\"boom\") }",
        "pub fn setup() { workflows::run(\"unsafe\") }",
        "mod other; pub fn setup() { other::setup(); }",
        "pub fn setup() { let f = workflows::extend(\"x\"); for i in 0..512 {f.optional(\"x\");} }",
    ] {
        let mut edited = edit();
        edited.code = src.into();
        assert!(compose(&[edited]).is_err(), "{src}");
    }
    let mut helper = edit();
    helper.code = String::from(
        "fn add(f) {\n    f.step(\"check\", \"checks.foo\");\n}\npub fn setup() {\n    add(workflows::extend(\"saturn.implement\"));\n}",
    );
    let result = compose(&[base(), helper])?.remove(0);
    assert_eq!(result.steps[3].source.line, 2);
    Ok(())
}

#[test]
fn replacing_or_removing_a_step_does_not_transfer_ownership_of_its_id() {
    let source = package(
        "other",
        r#"
       pub fn setup() {
           let flow = workflows::extend("saturn.implement");
           flow.replace("implement", "agents.delegate");
           flow.optional("implement");
           flow.disable("implement");
       }
    "#,
        &["workflows.extend", "agents.delegate"],
    );
    assert!(
        compose(&[base(), source])
            .unwrap_err()
            .to_string()
            .contains("required step")
    );
    let disabled = extension(r#"flow.disable("review"); flow.step("review","checks.other");"#);
    assert!(
        compose(&[base(), disabled])
            .unwrap_err()
            .to_string()
            .contains("Duplicate step")
    );
    let context = extension(r#"flow.replace("test","tests.selected");"#);
    assert!(
        compose(&[base(), context])
            .unwrap_err()
            .to_string()
            .contains("failure input")
    );
}

#[test]
fn native_declaration_memory_is_bounded_even_for_repeated_values() {
    let payload = "a".repeat(4096);
    let mut source = extension("");
    source.code = format!(
        r#"
       pub fn setup() {{
           let flow = workflows::extend("saturn.implement");
           for _ in 0..40 {{ flow.step("test","{payload}"); }}
       }}"#
    );
    let reason = compose(&[base(), source]).unwrap_err().to_string();
    assert!(reason.contains("128 KiB"), "{reason}");
}
