use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

pub fn split_words(s: &str) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' && chars.peek().is_some() {
                cur.push(chars.next().unwrap());
            } else {
                cur.push(c);
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            has = true;
        } else if c == '\\' && chars.peek().is_some() {
            cur.push(chars.next().unwrap());
            has = true;
        } else if c.is_whitespace() {
            if has || !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            has = false;
        } else {
            cur.push(c);
        }
    }
    if let Some(q) = quote {
        anyhow::bail!("unclosed {q} in: {s}");
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

static WHOLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{(\w+)\}$").unwrap());
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w+=\{(\w+)\}$").unwrap());
static VAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").unwrap());

pub type Vars<'a> = HashMap<&'a str, Option<String>>;

pub fn vars<'a>(pairs: &[(&'a str, Option<&str>)]) -> Vars<'a> {
    pairs
        .iter()
        .map(|(k, v)| (*k, v.map(|s| s.to_string())))
        .collect()
}

pub fn fill_template(template: &str, vars: &Vars) -> anyhow::Result<Vec<String>> {
    let get = |k: &str| {
        vars.get(k)
            .and_then(|v| v.clone())
            .filter(|v| !v.is_empty())
    };
    let mut out: Vec<String> = Vec::new();
    for w in split_words(template)? {
        if let Some(m) = WHOLE.captures(&w) {
            match get(&m[1]) {
                Some(v) => out.push(v),
                None => {
                    if out.last().is_some_and(|p| p.starts_with('-')) {
                        out.pop();
                    }
                }
            }
            continue;
        }
        // An empty VAR= would override the agent's own default with "", so drop the assignment instead.
        if let Some(m) = ASSIGN.captures(&w)
            && get(&m[1]).is_none()
        {
            continue;
        }
        out.push(
            VAR.replace_all(&w, |c: &regex::Captures| {
                vars.get(&c[1]).and_then(|v| v.clone()).unwrap_or_default()
            })
            .into_owned(),
        );
    }
    Ok(out)
}

static SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w@%+=:,./-]+$").unwrap());

pub fn quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".into();
    }
    if SAFE.is_match(arg) {
        return arg.into();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn display(argv: &[String]) -> String {
    argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quotes() {
        assert_eq!(
            split_words(r#"a "b c" 'd e' f\ g"#).unwrap(),
            vec!["a", "b c", "d e", "f g"]
        );
        assert_eq!(split_words(r#"x """#).unwrap(), vec!["x", ""]);
        assert!(split_words("a 'b").is_err());
    }

    #[test]
    fn fills_and_drops_empty() {
        let v = vars(&[("model", None), ("prompt", Some("hi there"))]);
        assert_eq!(
            fill_template("claude --model {model} {prompt}", &v).unwrap(),
            vec!["claude", "hi there"]
        );
        assert_eq!(
            fill_template("env X={model} agy", &v).unwrap(),
            vec!["env", "agy"]
        );
        assert_eq!(
            display(&["a b".into(), "c".into(), "it's".into()]),
            r#"'a b' c 'it'\''s'"#
        );
    }

    #[test]
    fn keeps_prompts_as_one_argument() {
        let v = vars(&[("prompt", Some(r#"say "hi"; rm -rf /"#))]);
        let argv = fill_template("codex {prompt}", &v).unwrap();
        assert_eq!(argv, vec!["codex", r#"say "hi"; rm -rf /"#]);
        assert_eq!(display(&argv), r#"codex 'say "hi"; rm -rf /'"#);
        let v = vars(&[("model", Some("opus")), ("prompt", Some("fix it"))]);
        assert_eq!(
            fill_template("claude --model {model} {prompt}", &v).unwrap(),
            vec!["claude", "--model", "opus", "fix it"]
        );
    }
}
