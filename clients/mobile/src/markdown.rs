//! Portable, data-only Markdown blocks. External links, HTML and images
//! remain text until an explicit platform action is supplied.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    #[default]
    Body,
    Heading,
    Quote,
    Code,
    List,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub text: String,
}

pub fn blocks(input: &str) -> Vec<Block> {
    let mut result = Vec::new();
    let mut block = Block::default();
    let flush = |block: &mut Block, out: &mut Vec<Block>| {
        if !block.text.trim().is_empty() {
            out.push(std::mem::take(block));
        } else {
            *block = Block::default();
        }
    };
    let mut quote = false;
    for event in Parser::new_ext(input, Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                flush(&mut block, &mut result);
                block.kind = Kind::Heading;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut block, &mut result);
                block.kind = Kind::Code;
            }
            Event::Start(Tag::Item) => {
                flush(&mut block, &mut result);
                block.kind = Kind::List;
                block.text.push_str("•  ");
            }
            Event::Start(Tag::BlockQuote(_)) => quote = true,
            Event::Start(Tag::Paragraph) if quote => block.kind = Kind::Quote,
            Event::End(TagEnd::BlockQuote(_)) => quote = false,
            Event::End(TagEnd::TableCell) => block.text.push_str("    "),
            Event::End(
                TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::CodeBlock
                | TagEnd::Item,
            ) => flush(&mut block, &mut result),
            Event::Text(text) | Event::Code(text) => block.text.push_str(&text),
            Event::SoftBreak | Event::HardBreak => block.text.push('\n'),
            Event::TaskListMarker(done) => block.text.push_str(if done { "[x] " } else { "[ ] " }),
            _ => (),
        }
    }
    flush(&mut block, &mut result);
    result
}
