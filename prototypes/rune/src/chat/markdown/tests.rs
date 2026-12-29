use super::*;
use rune_kit_core::markdown::Style;

fn parsed(input: &str) -> Rc<Vec<Block>> {
    parse_cached_with_transform(input, dialect(), &source::transform())
}

#[test]
fn explicit_and_automatic_links_do_not_change_code() {
    let blocks =
        parsed("**b** [link](https://x.test) *é* and https://example.test/a. `![a](b.png)`");
    let [Block::Para(line)] = blocks.as_slice() else {
        panic!("{blocks:?}");
    };
    assert_eq!(
        line.links
            .iter()
            .map(|(_, _, href)| href)
            .collect::<Vec<_>>(),
        ["https://x.test", "https://example.test/a"]
    );
    assert!(line.text.contains("![a](b.png)"));
    for kind in [Style::Em, Style::Strong, Style::Code] {
        assert!(line.spans.iter().any(|(_, _, style)| style == &kind));
    }
}

#[test]
fn pictures_keep_balanced_spaces_and_file_urls() {
    for (raw, path) in [
        ("See ![the shot](out/a.png) now", "out/a.png"),
        ("![](/tmp/my shot (2).png)", "/tmp/my shot (2).png"),
        ("![a](</tmp/my shot.png> \"Title\")", "/tmp/my shot.png"),
        (
            "![a](file:///tmp/my%20shot.png)",
            "file:///tmp/my%20shot.png",
        ),
        ("![logo](https://x.test/a.png)", "https://x.test/a.png"),
    ] {
        let blocks = parsed(raw);
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b,Block::Image{src,..} if src==path)),
            "{raw}: {blocks:?}"
        );
    }
    let blocks = parsed("`![a](/tmp/my shot.png)`");
    assert!(matches!(&blocks[0],Block::Para(line) if line.text.contains("![a](/tmp/my shot.png)")));
}

#[test]
fn inline_and_display_math_keep_original_notation() {
    for math in [
        "$a^pb^pc^p$",
        r"$S \to TC$",
        r"\(x_1\)",
        "$$x$$",
        r"\[x\]",
        "$L_1$",
    ] {
        let input = format!("Before **{math}** after");
        let blocks = parsed(&input);
        let [Block::Para(line)] = blocks.as_slice() else {
            panic!("{blocks:?}");
        };
        assert!(
            line.spans
                .iter()
                .any(|&(a, b, kind)| kind == Style::Math
                    && &line.text[a as usize..b as usize] == math),
            "{input} {line:?}"
        );
    }
    for raw in ["$$\nx\n- y\n$$", "\\[\nx\n+ y\n\\]"] {
        let blocks = parsed(&format!("before\n{raw}\nafter"));
        assert!(
            matches!(blocks.as_slice(),[Block::Para(_),Block::Code(text),Block::Para(_)] if text.contains(" x")||text.starts_with('x')),
            "{blocks:?}"
        );
    }
    let blocks = parsed(
        r"| Task | Answer |
| --- | --- |
| $L_1$ | $|x| \le p$ |",
    );
    let [Block::Table(table)] = blocks.as_slice() else {
        panic!("{blocks:?}");
    };
    let mut table = table.clone();
    table::restore_bars(&mut table, &source::bar("$|x|$").unwrap());
    assert_eq!(table.rows[0][1].text, r"$|x| \le p$");
    assert!(
        table.rows[0][1]
            .spans
            .iter()
            .any(|(_, _, style)| *style == Style::Math)
    );
}

#[test]
fn money_literals_and_incomplete_formulae_are_not_rendered() {
    for input in ["$5 and $10", r"\$x$", "$x_1", "$$x$", r"\(x", "`$x$`"] {
        let blocks = parsed(input);
        assert!(
            matches!(&blocks[0],Block::Para(line) if !line.spans.iter().any(|(_,_,kind)|*kind==Style::Math)),
            "{input}: {blocks:?}"
        );
        if !input.starts_with(char::from(96)) {
            let Block::Para(line) = &blocks[0] else {
                unreachable!()
            };
            assert_eq!(line.text, input);
        }
    }
    let blocks = parsed("```tex\n$$\nx\n$$\n```");
    assert!(
        matches!(&blocks[0],Block::Code(body) if body=="$$\nx\n$$"),
        "{blocks:?}"
    );
}

#[test]
fn closed_shell_fences_and_only_safe_single_lines_can_offer_confirmation() {
    for valid in ["bash", "sh", "shell", "zsh", "FiSh"] {
        assert!(code::runnable(valid, "printf a"));
    }
    for invalid in [
        "",
        "  \t",
        "a\nb",
        "echo a\r",
        "a \u{200c}b",
        "a\u{202e}b",
        "echo \u{feff}",
        "echo x\\   ",
        "a\u{1b}b",
        "a\u{2028}b",
    ] {
        assert!(!code::runnable("sh", invalid));
    }
    assert!(!code::runnable("powershell", "printf a"));
    let fences = source::fences(
        "Test\n\n```sh title=\"Build demo\"\nprintf ok\n```\n~~~rust ./src/x.rs\nfn main() {}\n~~~\n```shell\nprintf ok",
    );
    assert_eq!(fences.len(), 3);
    assert_eq!(fences[0].title(), Some("Build demo"));
    assert_eq!(fences[1].title(), Some("./src/x.rs"));
    assert!(fences[0].complete() && fences[1].complete());
    assert!(!fences[2].complete());
    assert!(fences[0].matches("sh", "printf ok"));
    assert!(!fences[0].matches("bash", "printf ok"));
}

#[test]
fn document_controls_are_independent_and_bounded() {
    let mut state = Interaction::default();
    state.change("a").details.insert(1, true);
    let held = state.view("a");
    state.change("a").details.insert(1, false);
    assert_eq!(held.details.get(&1), Some(&true));
    assert_eq!(state.view("a").details.get(&1), Some(&false));
    assert_eq!(state.view("b").details.get(&1), None);
    for i in 0..200 {
        state.change(&i.to_string());
    }
    assert!(state.docs.len() <= 96);
}

#[test]
fn tex_bars_and_incomplete_openers_do_not_corrupt_code_or_link_destinations() {
    let raw = r"| A | B |
| --- | --- |
| \vert{} | \(|x|\) |";
    let blocks = parsed(raw);
    let [Block::Table(table)] = blocks.as_slice() else {
        panic!("{blocks:?}");
    };
    let mut table = table.clone();
    let marker = source::bar(raw).unwrap();
    assert_ne!(marker, r"\vert{}");
    table::restore_bars(&mut table, &marker);
    assert_eq!(table.rows[0][1].text, r"\(|x|\)");
    let body = r"echo '\$x$ \(x'";
    let blocks = parsed(&format!("```sh\n{body}\n```"));
    assert!(matches!(&blocks[0],Block::Code(code) if code==body));
    let blocks = parsed(r"`\$escape`");
    assert!(matches!(&blocks[0],Block::Para(line) if line.text.contains(r"\$escape")));
}
