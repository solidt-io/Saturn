//! Static HTML fragments are converted to native, inert Rune elements. The
//! preview has no DOM, navigation, external resources or script execution.
//! Keep the element and attribute lists in sync with protocol/preview.ts.
use html5ever::{QualName, local_name, namespace_url, ns, parse_fragment, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use rune_ui::{Color, El, TextStyle, col, el, row, text};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}

const TAGS: &str = "main article aside section header footer nav div span p strong em b i small h1 h2 h3 h4 h5 h6 ul ol li dl dt dd hr br label button input textarea select option table thead tbody tr th td code pre blockquote a";
const ATTRS: &str = "id class type placeholder value disabled checked aria-label role style";
const MAX_NODES: usize = 4096;
const PROPERTIES: &str = "display flex-direction flex-grow flex flex-wrap align-items justify-content gap grid-template-columns text-align font-weight font-size font-family color background background-color width height max-width min-height max-height padding padding-top padding-right padding-bottom padding-left margin margin-top margin-right margin-bottom margin-left border border-radius";
// Keep a fragment full of repeated selectors bounded even on the UI thread.
const MAX_RULE_CHECKS: usize = 150_000;

type Props = BTreeMap<String, String>;

#[derive(Default)]
pub struct Preview {
    nodes: Vec<Node>,
    pub ids: Vec<String>,
    pub duplicates: BTreeSet<String>,
    pub limited: bool,
    count: usize,
    checks: usize,
}

enum Node {
    Text(String),
    Element {
        tag: String,
        attrs: Props,
        style: Props,
        children: Vec<Node>,
    },
}

struct Rule {
    selector: Vec<String>,
    properties: Rc<Props>,
    specificity: (usize, usize, usize),
}

fn properties(body: &str, limited: &mut bool) -> Props {
    body.split(';')
        .filter_map(|pair| {
            let (key, value) = pair.split_once(':')?;
            let value = value.trim().trim_end_matches("!important").trim();
            let key = key.trim().to_ascii_lowercase();
            if value.is_empty() {
                return None;
            }
            if value.len() > 256
                || value.contains("url(")
                || !PROPERTIES.split_whitespace().any(|name| name == key)
            {
                *limited = true;
                return None;
            }
            Some((key, value.to_owned()))
        })
        .collect()
}

fn stylesheet(css: &str, limited: &mut bool) -> Vec<Rule> {
    let mut plain = String::new();
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        plain.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, tail)| tail);
    }
    plain.push_str(rest);
    let mut rules = Vec::new();
    for piece in plain.split('}') {
        let Some((selectors, body)) = piece.split_once('{') else {
            continue;
        };
        let props = Rc::new(properties(body, limited));
        for selector in selectors.split(',').map(str::trim) {
            if selector.is_empty()
                || selector.len() > 256
                || selector.contains(['@', ':', '[', '>', '+', '~'])
            {
                *limited = true;
                continue;
            }
            let parts: Vec<String> = selector.split_whitespace().map(str::to_owned).collect();
            let specificity = (
                selector.matches('#').count(),
                selector.matches('.').count(),
                parts
                    .iter()
                    .filter(|x| !x.starts_with(['#', '.', '*']))
                    .count(),
            );
            rules.push(Rule {
                selector: parts,
                properties: props.clone(),
                specificity,
            });
            if rules.len() >= 1024 {
                *limited = true;
                break;
            }
        }
        if rules.len() >= 1024 {
            *limited = true;
            break;
        }
    }
    rules.sort_by_key(|r| r.specificity);
    rules
}

fn matches_compound(mut item: &str, tag: &str, attrs: &Props) -> bool {
    while !item.is_empty() {
        let prefix = item.as_bytes()[0];
        let value = if matches!(prefix, b'#' | b'.') {
            &item[1..]
        } else {
            item
        };
        let n = value.find(['#', '.']).unwrap_or(value.len());
        let Some(part) = value.get(..n).filter(|x| !x.is_empty()) else {
            return false;
        };
        let found = match prefix {
            b'#' => attrs.get("id").is_some_and(|id| id == part),
            b'.' => attrs
                .get("class")
                .is_some_and(|v| v.split_whitespace().any(|name| name == part)),
            _ => part == "*" || part == tag,
        };
        if !found {
            return false;
        }
        item = &value[n..];
    }
    true
}

impl Rule {
    fn applies(&self, path: &[(&str, &Props)]) -> bool {
        let Some((last, ancestors)) = self.selector.split_last() else {
            return false;
        };
        let Some(((tag, attrs), rest)) = path.split_last() else {
            return false;
        };
        if !matches_compound(last, tag, attrs) {
            return false;
        }
        let mut parents = rest.iter().rev();
        ancestors
            .iter()
            .rev()
            .all(|selector| parents.any(|(tag, attrs)| matches_compound(selector, tag, attrs)))
    }
}

impl Preview {
    pub fn parse(html: &str, css: &str) -> Self {
        let mut out = Self::default();
        // Avoid feeding an arbitrarily deep token stream into the fragment
        // parser before its result can be checked against the node budget.
        if html.len() + css.len() > 1_000_000
            || html.match_indices('<').nth(3 * MAX_NODES).is_some()
        {
            out.limited = true;
            return out;
        }
        let dom = parse_fragment(
            RcDom::default(),
            Default::default(),
            QualName::new(None, ns!(html), local_name!("body")),
            vec![],
        )
        .one(html);
        let rules = stylesheet(css, &mut out.limited);
        if let Some(root) = dom.document.children.borrow().first() {
            out.nodes = out.children(root, &rules, &[], 0);
        }
        out
    }

    fn children(
        &mut self,
        parent: &Handle,
        rules: &[Rule],
        path: &[(&str, &Props)],
        depth: usize,
    ) -> Vec<Node> {
        let mut out = vec![];
        if depth > 60 {
            self.limited = true;
            return out;
        }
        for child in parent.children.borrow().iter() {
            if self.count >= MAX_NODES {
                self.limited = true;
                break;
            }
            self.count += 1;
            match &child.data {
                NodeData::Text { contents } => {
                    let value = contents.borrow();
                    let value = if path.last().is_some_and(|(tag, _)| *tag == "pre") {
                        value.to_string()
                    } else {
                        value.split_whitespace().collect::<Vec<_>>().join(" ")
                    };
                    if !value.is_empty() {
                        out.push(Node::Text(value));
                    }
                }
                NodeData::Element { name, attrs, .. }
                    if name.ns == ns!(html)
                        && TAGS
                            .split_whitespace()
                            .any(|tag| tag == name.local.as_ref()) =>
                {
                    let tag = name.local.to_string();
                    let attrs = attrs
                        .borrow()
                        .iter()
                        .filter(|a| {
                            let ok = a.name.ns == ns!()
                                && ATTRS.split_whitespace().any(|v| v == a.name.local.as_ref())
                                && match a.name.local.as_ref() {
                                    "id" => a.value.len() <= 128,
                                    "class" => a.value.len() <= 512,
                                    _ => true,
                                };
                            self.limited |= !ok;
                            ok
                        })
                        .map(|a| (a.name.local.to_string(), a.value.to_string()))
                        .collect::<Props>();
                    if let Some(id) = attrs.get("id").filter(|x| !x.is_empty()) {
                        if self.ids.contains(id) {
                            self.duplicates.insert(id.clone());
                        } else if self.ids.len() < 500 {
                            self.ids.push(id.clone());
                        } else {
                            self.limited = true;
                        }
                    }
                    let mut path = path.to_vec();
                    path.push((&tag, &attrs));
                    let mut style = Props::new();
                    for rule in rules {
                        self.checks += 1;
                        if self.checks > MAX_RULE_CHECKS {
                            self.limited = true;
                            break;
                        }
                        if rule.applies(&path) {
                            style.extend(
                                rule.properties.iter().map(|(k, v)| (k.clone(), v.clone())),
                            );
                        }
                    }
                    if let Some(local) = attrs.get("style") {
                        style.extend(properties(local, &mut self.limited));
                    }
                    let children = self.children(child, rules, &path, depth + 1);
                    out.push(Node::Element {
                        tag,
                        attrs,
                        style,
                        children,
                    });
                }
                NodeData::Element { .. } => self.limited = true,
                _ => {}
            }
        }
        out
    }

    pub fn render(&self, scale: f32, selected: Option<&str>) -> El {
        self.content(scale, selected).h_full().clip_soft(0.)
    }

    /// Preserve intrinsic height inside the host's own scroll container.
    pub fn scrollable(&self, scale: f32) -> El {
        self.content(scale, None)
    }

    fn content(&self, scale: f32, selected: Option<&str>) -> El {
        let style = Text {
            size: 18.,
            weight: 400.,
            color: c(0),
            scale,
            mono: false,
        };
        let mut frame = col().w_full().inert();
        for node in &self.nodes {
            frame = frame.child(node.render(style, false, selected));
        }
        frame
    }
}

fn color(value: &str) -> Option<Color> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.bytes().all(|x| x.is_ascii_hexdigit()) {
            return None;
        }
        let number = |s: &str| u32::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 | 4 => {
                let double: String = hex.chars().flat_map(|ch| [ch, ch]).collect();
                color(&format!("#{double}"))
            }
            6 => Some(c(number(hex)?)),
            8 => Some(c(number(&hex[..6])?).alpha(number(&hex[6..])? as f32 / 255.)),
            _ => None,
        };
    }
    if let Some(rgb) = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("rgba("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let mut parts = rgb.split(',').map(str::trim);
        let rgb = u32::from_be_bytes([
            0,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ]);
        return Some(
            c(rgb).alpha(
                parts
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .unwrap_or(1.)
                    .clamp(0., 1.),
            ),
        );
    }
    Some(match value {
        "transparent" => Color::TRANSPARENT,
        "white" => c(0xffffff),
        "black" => c(0),
        "gray" | "grey" => c(0x808080),
        "red" => c(0xff0000),
        "green" => c(0x008000),
        "blue" => c(0x0000ff),
        "yellow" => c(0xffff00),
        "purple" => c(0x800080),
        "orange" => c(0xffa500),
        "pink" => c(0xffc0cb),
        "navy" => c(0x000080),
        _ => return None,
    })
}

fn number(value: &str) -> Option<f32> {
    value
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(-8192., 8192.))
}

fn length(value: &str, em: f32) -> Option<f32> {
    let n = if let Some(v) = value.strip_suffix("rem") {
        number(v)? * 16.
    } else if let Some(v) = value.strip_suffix("em") {
        number(v)? * em
    } else {
        number(value.strip_suffix("px").unwrap_or(value))?
    };
    Some(n.clamp(-8192., 8192.))
}

#[derive(Clone, Copy)]
struct Text {
    size: f32,
    weight: f32,
    color: Color,
    scale: f32,
    mono: bool,
}

impl Text {
    fn render(self, value: &str) -> El {
        let size = (self.size * self.scale).max(1.);
        let style = TextStyle::new(size, self.weight).lh(size * 1.35);
        text(value.to_owned())
            .font(if self.mono { style.mono() } else { style })
            .color(self.color)
            .wrap()
            .shrink()
    }
}

fn edges(style: &Props, name: &str, em: f32, default: [f32; 4]) -> [f32; 4] {
    let values = style
        .get(name)
        .into_iter()
        .flat_map(|v| v.split_whitespace())
        .filter_map(|v| length(v, em))
        .collect::<Vec<_>>();
    let mut sides = match values.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => default,
    };
    for (i, key) in ["top", "right", "bottom", "left"].iter().enumerate() {
        if let Some(v) = style
            .get(&format!("{name}-{key}"))
            .and_then(|v| length(v, em))
        {
            sides[i] = v;
        }
    }
    sides
}

impl Node {
    fn render(&self, mut ink: Text, in_row: bool, selected: Option<&str>) -> El {
        let (tag, attrs, p, children) = match self {
            Self::Text(value) => return ink.render(value),
            Self::Element {
                tag,
                attrs,
                style,
                children,
            } => (tag.as_str(), attrs, style, children),
        };
        let get = |key: &str| p.get(key).map_or("", String::as_str);
        if get("display") == "none" {
            return el();
        }
        let scale = ink.scale;
        let is_header = matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        let control = matches!(tag, "button" | "input" | "textarea" | "select");
        let horizontal = (get("display") == "flex" && get("flex-direction") != "column")
            || matches!(tag, "tr" | "label" | "button" | "li");
        if is_header || matches!(tag, "strong" | "b" | "th") {
            ink.weight = 700.;
        }
        ink.weight = match get("font-weight") {
            "normal" => 400.,
            "bold" => 700.,
            v => number(v).unwrap_or(ink.weight).clamp(100., 900.),
        };
        ink.size = length(get("font-size"), ink.size)
            .unwrap_or(
                ink.size
                    * match tag {
                        "h1" => 2.,
                        "h2" => 1.5,
                        "h3" => 1.17,
                        "small" | "h5" => 0.83,
                        "h6" => 0.67,
                        _ => 1.,
                    },
            )
            .clamp(1., 512.);
        ink.mono |= matches!(tag, "pre" | "code") || get("font-family").contains("mono");
        if let Some(color) = color(get("color")) {
            ink.color = color;
        }
        let px = |name: &str| length(get(name), ink.size).map(|v| v * scale);
        let mut body = if horizontal { row() } else { col() }.min_w(0.);
        if let Some(v) = get("width").strip_suffix('%').and_then(number) {
            body = body.w_frac((v / 100.).clamp(0., 2.));
        } else if let Some(w) = px("width") {
            body = body.w(w.max(0.));
        } else if !in_row && (control || matches!(tag, "span" | "a")) {
            body = body.self_start();
        } else if !in_row {
            body = body.w_full();
        }
        if let Some(v) = get("height").strip_suffix('%').and_then(number) {
            body = body.h_frac((v / 100.).clamp(0., 2.));
        } else if let Some(h) = px("height") {
            body = body.h(h.max(0.));
        }
        if let Some(v) = px("max-width") {
            body = body.max_w(v);
        }
        if let Some(v) = px("min-height") {
            body = body.min_h(v);
        }
        if let Some(v) = px("max-height") {
            body = body.max_h(v);
        }
        if let Some(v) = number(get("flex-grow")).or_else(|| number(get("flex"))) {
            body = body.grow(v.max(0.)).shrink();
        }
        if let Some(gap) = px("gap") {
            body = body.gap(gap);
        }
        if get("flex-wrap") == "wrap" {
            body = body.flex_wrap();
        }
        if get("display") == "grid" {
            let spec = get("grid-template-columns");
            let cols = spec
                .strip_prefix("repeat(")
                .and_then(|v| v.split(',').next()?.trim().parse::<usize>().ok())
                .unwrap_or_else(|| spec.split_whitespace().count())
                .clamp(1, 32);
            body = body.equal_columns(cols);
        }
        body = match get("justify-content") {
            "center" => body.justify_center(),
            "space-between" => body.justify_between(),
            "end" | "flex-end" => body.justify_end(),
            _ => body,
        };
        body = match get("align-items") {
            "center" => body.items_center(),
            "flex-start" | "start" => body.items_start(),
            "flex-end" | "end" => body.items_end(),
            _ => body,
        };
        if get("text-align") == "center" {
            body = body.center();
        }
        let defaults = if control { [6., 12., 6., 12.] } else { [0.; 4] };
        let [a, b, d, e] = edges(p, "padding", ink.size, defaults).map(|v| v.max(0.) * scale);
        body = body.pt(a).pr(b).pb(d).pl(e);
        let margin = if is_header {
            ink.size * 0.55
        } else if matches!(tag, "p" | "ul" | "ol") {
            ink.size * 0.7
        } else {
            0.
        };
        let [a, b, d, e] =
            edges(p, "margin", ink.size, [margin, 0., margin, 0.]).map(|v| v * scale);
        body = body.mt(a).mr(b).mb(d).ml(e);
        if get("margin").ends_with("auto") {
            body = body.self_center();
        }
        if let Some(bg) = color(get("background-color")).or_else(|| color(get("background"))) {
            body = body.fill(bg);
        } else if control {
            body = body.fill(c(if tag == "button" { 0xefefef } else { 0xffffff }));
        }
        if let Some(r) = px("border-radius") {
            body = body.radius(r.max(0.));
        }
        let border = get("border");
        if !border.is_empty() && border != "none" && border != "0" {
            let width = border
                .split_whitespace()
                .find_map(|v| length(v, ink.size))
                .unwrap_or(1.);
            let stroke = border
                .split_whitespace()
                .find_map(color)
                .unwrap_or(ink.color);
            body = body.border(width.max(0.) * scale, stroke);
        } else if control && border.is_empty() && get("background").is_empty() {
            body = body.border(scale, c(0x999999));
        }
        if let Some(id) = attrs.get("id")
            && selected == Some(id.as_str())
        {
            body = body.border(5. * scale, c(0x7352ff));
        }
        if tag == "hr" {
            return body.h(scale).fill(c(0xcccccc));
        }
        if tag == "br" {
            return body.h(ink.size * scale);
        }
        if tag == "li" {
            body = body.child(ink.render("• "));
        }
        if matches!(tag, "input" | "textarea") && children.is_empty() {
            let value = if attrs.get("type").is_some_and(|v| v == "checkbox") {
                if attrs.contains_key("checked") {
                    "☑"
                } else {
                    "☐"
                }
            } else {
                attrs
                    .get("value")
                    .or_else(|| attrs.get("placeholder"))
                    .map_or(" ", String::as_str)
            };
            body = body.child(ink.render(value));
        }
        for child in children {
            body = body.child(child.render(ink, horizontal, selected));
        }
        body
    }
}

#[test]
fn preview_is_inert_and_filters_unsafe_elements_and_css() {
    let output = Preview::parse(
        r#"<script id="ignored"></script><svg id="ignore"><foreignObject><p id="bad">No</p></foreignObject></svg><a id="ok" onclick="foo()" href="https://invalid"><span class="tag">Go</span></a><input id="ok">"#,
        r#"#ok .tag{color:#abc} span { color: red; background:url(https://invalid) }"#,
    );
    assert_eq!(output.ids, ["ok"]);
    assert!(output.limited);
    assert!(output.duplicates.contains("ok"));
    let Node::Element {
        attrs, children, ..
    } = &output.nodes[0]
    else {
        panic!()
    };
    assert_eq!(attrs.len(), 1);
    let Node::Element { style, .. } = &children[0] else {
        panic!()
    };
    assert_eq!(style["color"], "#abc");
    assert!(!style.contains_key("background"));
    let overflow = Preview::parse(&"<span></span>".repeat(MAX_NODES + 1), "");
    assert!(overflow.limited);
    assert_eq!(overflow.count, MAX_NODES);
}
