//! Limit collected diagnostics to what the native inspector shows. Raw
//! network headers, request bodies and remote handles never reach Rune.
use super::{Wire, address};
use anyhow::Result;
use serde_json::{Value, json};

pub fn enable(wire: &mut Wire, on: bool) -> Result<()> {
    for domain in ["Network", "Runtime", "Log"] {
        wire.call(
            &format!("{domain}.{}", if on { "enable" } else { "disable" }),
            json!({}),
        )?;
    }
    Ok(())
}

pub fn compact(value: &mut Value) {
    let Some(method) = value["method"].as_str() else {
        return;
    };
    let p = &value["params"];
    let (kind, line) = match method {
        "Network.requestWillBeSent" => {
            let r = &p["request"];
            (
                "Requests",
                format!(
                    "{} {}",
                    r["method"].as_str().unwrap_or_default(),
                    address::public(r["url"].as_str().unwrap_or_default())
                ),
            )
        }
        "Network.responseReceived" => {
            let r = &p["response"];
            (
                "Requests",
                format!(
                    "{} {}  {}",
                    r["status"],
                    address::public(r["url"].as_str().unwrap_or_default()),
                    r["mimeType"].as_str().unwrap_or_default()
                ),
            )
        }
        "Network.loadingFailed" => (
            "Requests",
            format!("Failed  {}", p["errorText"].as_str().unwrap_or_default()),
        ),
        "Log.entryAdded" => (
            "Console",
            p["entry"]["text"].as_str().unwrap_or_default().into(),
        ),
        "Runtime.exceptionThrown" => {
            let details = &p["exceptionDetails"];
            (
                "Console",
                details["exception"]["description"]
                    .as_str()
                    .or_else(|| details["text"].as_str())
                    .unwrap_or("Uncaught exception")
                    .into(),
            )
        }
        "Runtime.consoleAPICalled" => {
            let mut line = p["type"].as_str().unwrap_or("log").to_owned();
            for entry in p["args"].as_array().into_iter().flatten().take(6) {
                line.push(' ');
                let text = entry["value"]
                    .as_str()
                    .or_else(|| entry["description"].as_str());
                match text {
                    Some(text) => line.extend(text.chars().take(250)),
                    None if entry["value"].is_number() || entry["value"].is_boolean() => {
                        line.push_str(&entry["value"].to_string())
                    }
                    _ => line.push_str("…"),
                }
            }
            ("Console", line)
        }
        m if m.starts_with("Runtime.") || m.starts_with("Network.") || m.starts_with("Log.") => {
            *value = Value::Null;
            return;
        }
        _ => return,
    };
    *value = json!({"method":"diagnostic","params":{"category":kind,"text":line.chars().take(1100).collect::<String>()}});
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_output_omits_headers_credentials_and_queries() {
        let mut event = json!({"method":"Network.requestWillBeSent","params":{"request":{"method":"POST","url":"https://example.test/items?secret=1","headers":{"Authorization":"secret"},"postData":"secret"}}});
        compact(&mut event);
        assert_eq!(event["params"]["text"], "POST https://example.test/items");
        assert!(!event.to_string().contains("secret"));
    }
}
