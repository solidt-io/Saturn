use super::*;

#[test]
fn toggle_inline_formats_wraps_utf8_selection_and_is_undoable(){
    for (action,marker) in [(Action::Bold,"**"),(Action::Italic,"*"),(Action::Strike,"~~"),(Action::Inline,"\x60")]{
        let mut e=TextEdit::new("one Måne 🌒 here");
        let from="one ".len();
        let to=e.text.len()-" here".len();
        e.set_selection(from,to);
        edit::apply(&mut e,action);
        assert_eq!(e.text,format!("one {marker}Måne 🌒{marker} here"));
        assert_eq!(&e.text[e.anchor..e.focus],"Måne 🌒");
        let changed=e.text.clone();
        edit::apply(&mut e,Action::Undo);
        assert_eq!(e.text,"one Måne 🌒 here");
        edit::apply(&mut e,Action::Redo);
        assert_eq!(e.text,changed);
        e.set_selection(from+marker.len(),to+marker.len());
        edit::apply(&mut e,action);
        assert_eq!(e.text,"one Måne 🌒 here");
    }
}

#[test]
fn line_actions_keep_indent_while_converting_lists_and_checking_tasks(){
    let mut e=TextEdit::new("one\n  two");
    e.set_selection(0,e.text.len());
    for (action,expected) in [
        (Action::Numbered,"1. one\n  2. two"),(Action::Task,"- [ ] one\n  - [ ] two"),
        (Action::Heading,"## one\n  ## two"),(Action::Bullet,"- one\n  - two"),(Action::Quote,"> one\n  > two"),
        (Action::Quote,"one\n  two"),(Action::Task,"- [ ] one\n  - [ ] two"),
    ]{
        edit::apply(&mut e,action);
        assert_eq!(e.text,expected);
    }
    edit::check(&mut e);
    assert_eq!(e.text,"- [ ] one\n  - [x] two");
    edit::apply(&mut e,Action::Undo);
    assert_eq!(e.text,"- [ ] one\n  - [ ] two");
}

#[test]
fn changing_language_preserves_fence_body_info_and_delimiters(){
    let mut e=TextEdit::new("~~~rust {#sample}\nlet 値 = 3;\n~~~\nAfter");
    let start=e.text.find("let").unwrap();
    e.set_selection(start,start+3);
    edit::language(&mut e,"go");
    assert_eq!(e.text,"~~~go {#sample}\nlet 値 = 3;\n~~~\nAfter");
    assert_eq!(&e.text[e.anchor..e.focus],"let");
    edit::language(&mut e,"python\nnot-a-command");
    assert!(!e.text.contains("python"));
    edit::apply(&mut e,Action::Fence);
    assert_eq!(e.text,"let 値 = 3;\nAfter");
    let mut e=TextEdit::new("a \x60\x60\x60 sample");
    e.set_selection(0,e.text.len());
    edit::apply(&mut e,Action::Fence);
    assert!(e.text.starts_with("\x60\x60\x60\x60\n"));
    edit::apply(&mut e,Action::Fence);
    assert_eq!(e.text,"a \x60\x60\x60 sample");
}
