//! Parsing stream-json lines into [`ExecEvent`]s.

use caster_contracts::economy::TokenUsage;
use caster_contracts::exec::ExecEvent;
use serde_json::Value;

/// An event of `kind`.
pub fn event(kind: &str) -> ExecEvent {
    let mut e = ExecEvent::default();
    e.kind = kind.to_string();
    e
}

/// The text of a `content` value: a string, or the `text` of each text part of an array, joined by newlines.
pub fn content_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let texts: Vec<&str> = parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str).is_none_or(|t| t == "text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str).or_else(|| p.as_str()))
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        _ => None,
    }
}

/// A token usage object in any of the common spellings: `input_tokens`/`output_tokens` with
/// `cache_read_input_tokens` and `cache_creation_input_tokens`, `prompt_tokens`/`completion_tokens` with
/// `prompt_tokens_details.cached_tokens`, or `cached_input_tokens`. `input` is the uncached input.
pub fn usage(v: &Value) -> Option<TokenUsage> {
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    let output = n("output_tokens").or_else(|| n("completion_tokens"));
    let input = n("input_tokens").or_else(|| n("prompt_tokens"));
    if output.is_none() && input.is_none() {
        return None;
    }
    let cache_write = n("cache_creation_input_tokens").unwrap_or(0);
    let explicit_read = n("cache_read_input_tokens");
    let included_read = n("cached_input_tokens").or_else(|| {
        v.get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64)
    });
    let input = input.unwrap_or(0);
    let (input, cache_read) = match (explicit_read, included_read) {
        (Some(r), _) => (input, r),
        (None, Some(r)) => (input.saturating_sub(r), r),
        (None, None) => (input, 0),
    };
    Some(TokenUsage::new(input, cache_write, cache_read, output.unwrap_or(0)))
}

/// One line of a role-based or typed stream. Non-JSON lines give `None`.
pub fn parse_json(line: &str) -> Option<ExecEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if !v.is_object() {
        return None;
    }
    let session = v
        .get("session_id")
        .or_else(|| v.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut e = if let Some(role) = v.get("role").and_then(Value::as_str) {
        role_event(role, &v)
    } else if let Some(t) = v.get("type").and_then(Value::as_str) {
        typed_event(t, &v)
    } else {
        let mut e = event("other");
        e.raw = Some(v.clone());
        e
    };
    if e.session_id.is_none() {
        e.session_id = session;
    }
    if e.usage.is_none()
        && let Some(u) = v.get("usage").and_then(usage)
    {
        e.usage = Some(u);
        if e.kind == "other" {
            e.kind = "usage".into();
            e.raw = None;
        }
    }
    Some(e)
}

fn role_event(role: &str, v: &Value) -> ExecEvent {
    match role {
        "assistant" => {
            let calls: Vec<String> = v
                .get("tool_calls")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|c| {
                            c.pointer("/function/name")
                                .or_else(|| c.get("name"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let text = v.get("content").and_then(content_text).filter(|t| !t.trim().is_empty());
            if !calls.is_empty() {
                let mut e = event("tool_call");
                e.tool = Some(calls.join(","));
                e.text = text;
                e
            } else {
                let mut e = event("message");
                e.text = text;
                e
            }
        }
        "tool" => {
            let mut e = event("tool_result");
            e.tool = v.get("name").and_then(Value::as_str).map(str::to_string);
            e
        }
        _ => {
            let mut e = event("other");
            e.raw = Some(v.clone());
            e
        }
    }
}

fn typed_event(t: &str, v: &Value) -> ExecEvent {
    match t {
        "system" if v.get("subtype").and_then(Value::as_str) == Some("init") => event("init"),
        "assistant" => {
            let content = v.pointer("/message/content").unwrap_or(&Value::Null);
            let calls: Vec<String> = content
                .as_array()
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|p| p.get("type").and_then(Value::as_str) == Some("tool_use"))
                        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let text = content_text(content).filter(|t| !t.trim().is_empty());
            let mut e = if calls.is_empty() {
                event("message")
            } else {
                let mut e = event("tool_call");
                e.tool = Some(calls.join(","));
                e
            };
            e.text = text;
            if let Some(u) = v.pointer("/message/usage").and_then(usage) {
                e.usage = Some(u);
            }
            e
        }
        "user" => {
            let has_result = v
                .pointer("/message/content")
                .and_then(Value::as_array)
                .is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|p| p.get("type").and_then(Value::as_str) == Some("tool_result"))
                });
            if has_result {
                event("tool_result")
            } else {
                let mut e = event("other");
                e.raw = Some(v.clone());
                e
            }
        }
        "result" => {
            let mut e = event("end");
            e.text = v.get("result").and_then(Value::as_str).map(str::to_string);
            e
        }
        "error" => {
            let mut e = event("error");
            e.text = v
                .get("message")
                .or_else(|| v.pointer("/error/message"))
                .and_then(Value::as_str)
                .map(str::to_string);
            e
        }
        _ => {
            let mut e = event("other");
            e.raw = Some(v.clone());
            e
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_stream_reads_claude_result() {
        let e = parse_json(
            r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s-1","result":"done",
                "usage":{"input_tokens":12,"output_tokens":3,"cache_read_input_tokens":5}}"#,
        )
        .unwrap();
        assert_eq!(e.kind, "end");
        assert_eq!(e.session_id.as_deref(), Some("s-1"));
        assert_eq!(e.text.as_deref(), Some("done"));
        assert_eq!(e.usage, Some(TokenUsage::new(12, 0, 5, 3)));
    }
}
