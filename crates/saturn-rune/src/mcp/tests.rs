use super::*;
use serde_json::json;

fn module<'a>(package: &'a str, code: &'a str, grants: &'a [String]) -> Source<'a> {
    Source {
        package,
        identity: package,
        version: "1.0",
        checksum: "sample",
        file: "mcp.rn",
        code,
        grants,
    }
}

#[test]
fn standard_uses_only_public_declarations() -> Result<()> {
    macro_rules! bundled {
        ($name:literal) => {{
            let p = crate::package::Manifest::parse(
                $name,
                include_str!(concat!("../../../../packages/rune/", $name, "/plugin.toml")),
            )?;
            (
                $name,
                include_str!(concat!("../../../../packages/rune/", $name, "/mcp.rn")),
                p.grants,
            )
        }};
    }
    let packages = [
        bundled!("bots"),
        bundled!("design"),
        bundled!("tasks"),
        bundled!("wiki"),
        bundled!("orchestration"),
    ];
    let entries = packages
        .iter()
        .map(|(id, text, grants)| module(id, text, grants))
        .collect::<Vec<_>>();
    let registry = Registry::compile(&entries)?;
    let basic = registry.select("standard", &Facts::default())?;
    assert_eq!(basic.tools.len(), 25);
    assert_eq!(basic.tools[0].name, "delegate");
    assert!(
        basic
            .tools
            .iter()
            .all(|t| t.name != "skill" && t.name != "sessions_overview")
    );
    let facts = Facts {
        orchestrator: true,
        agents: vec!["demo".into()],
        agent_summary: "demo (large)".into(),
        skills: vec!["math".into()],
        skill_summary: "math".into(),
        guide: "Be specific".into(),
    };
    assert_eq!(registry.select("empty", &facts)?, Selection::default());
    let full = registry.select("standard", &facts)?;
    assert_eq!(full.tools.len(), 34);
    assert!(full.tools[0].description.contains("demo (large)"));
    assert_eq!(
        full.tools[0].input_schema["properties"]["agent"]["enum"],
        json!(["demo"])
    );
    assert!(full.instructions.contains("Be specific"));
    assert!(
        full.tools[0]
            .validate(&json!({"agent":"other","prompt":"anything"}))
            .is_err()
    );
    let entries = entries
        .into_iter()
        .filter(|s| s.package != "tasks")
        .collect::<Vec<_>>();
    let no_tasks = Registry::compile(&entries)?.select("standard", &facts)?;
    assert!(!no_tasks.instructions.contains("tasks_list"));
    assert!(no_tasks.tools.iter().all(|t| !t.name.starts_with("task")));
    Ok(())
}

#[test]
fn callbacks_edit_metadata_and_intercept_in_order() -> Result<()> {
    let grants = ["mcp.publish", "mcp.intercept", "mcp.instructions"].map(String::from);
    let code = r#"
    pub fn setup() {
        mcp::instructions("base");
        mcp::tool("a","base",#{"type":"object"}, echo);
        mcp::tool("b","next",#{"type":"object"}, reroute);
        mcp::resource("resource","test://sample","text/plain","One");
        mcp::prompt("example","Echo","{{word}}, {{other}}");
        mcp::before("check", gate);
        mcp::after("summary", format_result);
        let p=mcp::profile("review","Review","empty");
        p.include("sample");
        p.hide("b");
        p.publish("sample/b","second");
        p.rename("a","first");
        p.replace("first","sample/b");
        p.wrap("first","sample/check");
        p.wrap("first","sample/summary");
        p.allow_route("first","second");
        p.describe("first","Description");
        p.clear_instructions();
        p.instructions("review");
    }
    fn gate(ctx) { mcp::approve(ctx.arguments) }
    fn echo(ctx) { mcp::reply(ctx.arguments) }
    fn reroute(ctx) { mcp::route("second", ctx.arguments) }
    fn format_result(ctx) { mcp::reply(#{answer: ctx.result.answer}) }
    "#;
    let registry = Registry::compile(&[module("sample", code, &grants)])?;
    assert!(
        registry
            .select("standard", &Facts::default())?
            .tools
            .is_empty()
    );
    let selection = registry.select("sample/review", &Facts::default())?;
    assert_eq!(selection.instructions, "review");
    assert_eq!(selection.tools[0].name, "first");
    assert_eq!(selection.tools[0].description, "Description");
    assert_eq!(selection.tools[0].provider, "sample/b");
    assert_eq!(selection.tools[0].hooks, ["sample/check", "sample/summary"]);
    assert_eq!(
        selection.prompts[0].render(&json!({"word":"{{other}}","other":"yes"}))?,
        "{{other}}, yes"
    );
    assert!(selection.prompts[0].render(&json!({})).is_err());
    let args = json!({"ok":true});
    assert_eq!(
        registry.intercept("sample/check", json!({"arguments":args}))?,
        Decision::Approve(args.clone())
    );
    assert_eq!(
        registry.call("sample/b", json!({"arguments":args}))?,
        Decision::Route("second".into(), args)
    );
    assert_eq!(
        registry.intercept(
            "sample/summary",
            json!({"result":{"answer":42,"other":"secret"}})
        )?,
        Decision::Reply(json!({"answer":42}))
    );
    Ok(())
}

#[test]
fn malformed_modules_fail_before_activation() {
    let grants = ["mcp.publish", "mcp.intercept", "mcp.instructions"].map(String::from);
    for code in [
        r#"mcp::bind("sample","agents.delegate","Help",#{"type":"object"});"#,
        r#"mcp::bind("sample","mcp.configure","Help",#{"type":"object"});"#,
        r#"mcp::tool("sample","Help",#{"type":"object","unknown":123},cb);"#,
        r#"mcp::tool("a","A",#{"type":"object"},cb); mcp::tool("a","B",#{"type":"object"},cb);"#,
        r#"mcp::instructions("@wiki-guide");"#,
        r#"let p=mcp::profile("a","A","sample/b"); let q=mcp::profile("b","B","sample/a");"#,
        r#"let p=mcp::profile("a","A","standard"); p.wrap("missing","sample/hook");"#,
        r#"mcp::tool("a","A",#{"type":"object"},cb); let p=mcp::profile("a","A","empty"); p.include("sample"); p.allow_route("a","a");"#,
        r#"mcp::tool("a","A",#{"type":"object"},cb); mcp::tool("b","B",#{"type":"object"},cb); let p=mcp::profile("a","A","empty"); p.include("sample"); p.replace("a","sample/b"); p.replace("a","sample/a");"#,
        r#"loop {}"#,
    ] {
        let source =
            format!("pub fn setup() {{ {code} }} fn cb(ctx) {{ mcp::reply(ctx.arguments) }}");
        assert!(
            Registry::compile(&[module("sample", &source, &grants)]).is_err(),
            "unexpected success for {code}"
        );
    }
}

#[test]
fn team_profile_picks_an_installed_agent_for_the_requested_language() -> Result<()> {
    let base = crate::package::Manifest::parse(
        "orchestration",
        include_str!("../../../../packages/rune/orchestration/plugin.toml"),
    )?;
    let team = crate::package::Manifest::parse(
        "team-mcp",
        include_str!("../../../../examples/rune/extensions/team-mcp/plugin.toml"),
    )?;
    let receipts = crate::package::Manifest::parse(
        "team-summary",
        include_str!("../../../../examples/rune/extensions/team-summary/plugin.toml"),
    )?;
    let registry = Registry::compile(&[
        module(
            "orchestration",
            include_str!("../../../../packages/rune/orchestration/mcp.rn"),
            &base.grants,
        ),
        module(
            "team-summary",
            include_str!("../../../../examples/rune/extensions/team-summary/mcp.rn"),
            &receipts.grants,
        ),
        module(
            "team-mcp",
            include_str!("../../../../examples/rune/extensions/team-mcp/mcp.rn"),
            &team.grants,
        ),
    ])?;
    let s = registry.select("team-mcp/implementation", &Facts::default())?;
    assert_eq!(s.tools[0].provider, "team-mcp/isolated");
    let context = json!({"agents":["other","codex"],"callId":"sample","arguments":{"language":"rust","prompt":"Check tests"}});
    assert_eq!(
        registry.call("team-mcp/isolated", context)?,
        Decision::Call(
            "agents.delegate".into(),
            json!({"agent":"codex","prompt":"Check tests","branch":"mcp-sample"})
        )
    );
    let reviewer = registry.select("team-mcp/reviewer", &Facts::default())?;
    assert_eq!(reviewer.tools.len(), 2);
    assert_eq!(reviewer.resources.len(), 1);
    assert_eq!(reviewer.prompts.len(), 1);
    let status = registry.intercept("team-summary/receipt", json!({"result":{"id":"123"}}))?;
    assert_eq!(
        status,
        Decision::Reply(
            json!({"task":"123","lookup":{"tool":"status","arguments":{"task":"123"}}})
        )
    );
    Ok(())
}

#[test]
fn edit_keeps_a_formatter_pinned_but_disable_and_reenable_revokes_it() -> Result<()> {
    let grants = ["mcp.publish", "mcp.standard", "sessions.read"].map(String::from);
    let code = r#"
    pub fn setup() {
        mcp::bind("state","agents.status","Status",#{"type":"object"});
        mcp::format("state",shorten);
    }
    fn shorten(ctx) { mcp::reply(ctx.result.id) }
    "#;
    let compile = || Registry::compile(&[module("sample", code, &grants)]);
    let original = compile()?;
    let mut same = compile()?;
    same.inherit(&original, 2);
    assert_eq!(
        same.select("standard", &Facts::default())?,
        original.select("standard", &Facts::default())?
    );
    assert_eq!(
        same.format("sample/state", json!({"result":{"id":"a","secret":"b"}}))?,
        json!("a")
    );
    let mut reenabled = compile()?;
    reenabled.inherit(&Registry::default(), 4);
    assert_ne!(
        same.activation("sample/state")?,
        reenabled.activation("sample/state")?
    );
    assert_ne!(
        same.select("standard", &Facts::default())?,
        reenabled.select("standard", &Facts::default())?
    );
    Ok(())
}

#[test]
fn interpolation_is_bounded_and_never_treats_user_content_as_directives() -> Result<()> {
    let grants = ["mcp.instructions", "wiki.read", "mcp.standard"].map(String::from);
    let code = r#"
        pub fn setup() {
            mcp::instructions("Guide @wiki-guide");
            mcp::instructions("Skills @wiki-skills");
        }
    "#;
    let registry = Registry::compile(&[module("sample", code, &grants)])?;
    assert_eq!(
        registry.select("standard", &Facts::default())?.instructions,
        ""
    );
    let facts = Facts {
        guide: "@wiki-skills".into(),
        skill_summary: "sample".into(),
        ..Facts::default()
    };
    assert_eq!(
        registry.select("standard", &facts)?.instructions,
        "Guide @wiki-skills\n\nSkills sample"
    );
    let oversized = Facts {
        guide: "x".repeat(65536),
        ..Facts::default()
    };
    assert!(registry.select("standard", &oversized).is_err());
    Ok(())
}
