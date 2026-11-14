//! The tool call an executor CLI hands its pre-tool hook (`--format toolcall`): a JSON object with the tool's
//! name and input, and often the session's working directory.
//!
//! The reader accepts the shapes vendor CLIs use (`tool_name`/`tool_input`, their camel-case forms, and
//! `name`/`input`/`arguments`), and input sent as a JSON-encoded string. It never guesses a call it cannot
//! read: an object without a tool name is no call, and the guard blocks it.

use caster_policy::GuardCall;
use serde_json::{Map, Value, json};

/// Where the tool's name may sit, in order of preference.
const NAME_KEYS: &[&str] = &["tool_name", "toolName", "name", "tool"];
/// Where the tool's input may sit, in order of preference.
const INPUT_KEYS: &[&str] = &[
    "tool_input",
    "toolInput",
    "input",
    "arguments",
    "args",
    "parameters",
    "params",
];
/// Words in a tool's name that mark a shell: its plain-text input is a command line.
const SHELL_WORDS: &[&str] = &[
    "shell",
    "bash",
    "powershell",
    "pwsh",
    "terminal",
    "command",
    "cmd",
    "exec",
    "run",
];

/// A call read from stdin.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub call: GuardCall,
    /// The session's working directory, when the call carries one.
    pub cwd: Option<String>,
}

/// Reads a call; `None` when the bytes are not a JSON object naming a tool.
pub(crate) fn parse(bytes: &[u8]) -> Option<Call> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Value::Object(map) = serde_json::from_slice::<Value>(bytes).ok()? else {
        return None;
    };
    let name = NAME_KEYS
        .iter()
        .filter_map(|k| map.get(*k).and_then(Value::as_str))
        .find(|s| !s.trim().is_empty())?
        .to_string();
    let cwd = map
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let input = match INPUT_KEYS.iter().find_map(|k| map.get(*k)) {
        Some(v) => decode(&name, v.clone()),
        // No input key: every field is checked, so a call in an unknown shape cannot slip past.
        None => Value::Object(map),
    };
    Some(Call {
        call: GuardCall::Tool { name, input },
        cwd,
    })
}

/// The input as the checks read it: a JSON string is decoded, and plain text becomes a command line for a
/// shell tool or a patch text for any other.
fn decode(name: &str, v: Value) -> Value {
    match v {
        Value::String(s) => match serde_json::from_str::<Value>(&s) {
            Ok(inner @ (Value::Object(_) | Value::Array(_))) => unwrap_nested(inner),
            _ => {
                let lname = name.to_lowercase();
                if SHELL_WORDS.iter().any(|w| lname.contains(w)) {
                    json!({ "command": s })
                } else {
                    json!({ "input": s })
                }
            }
        },
        other => unwrap_nested(other),
    }
}

/// Decodes, one level down, an argument wrapper that holds a JSON object or array as a string.
fn unwrap_nested(v: Value) -> Value {
    let Value::Object(map) = v else {
        return v;
    };
    let mut out = Map::with_capacity(map.len());
    for (k, val) in map {
        let val = match val {
            Value::String(s) if INPUT_KEYS.contains(&k.as_str()) => match serde_json::from_str::<Value>(&s) {
                Ok(inner @ (Value::Object(_) | Value::Array(_))) => inner,
                _ => Value::String(s),
            },
            other => other,
        };
        out.insert(k, val);
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(bytes: &str) -> (String, Value, Option<String>) {
        match parse(bytes.as_bytes()) {
            Some(Call {
                call: GuardCall::Tool { name, input },
                cwd,
            }) => (name, input, cwd),
            other => panic!("{bytes}: {other:?}"),
        }
    }

    #[test]
    fn guard_bin_call_reads_vendor_shapes() {
        let (name, input, cwd) =
            tool(r#"{"tool_name":"shell","tool_input":{"command":"ls"},"cwd":"/w/c","session_id":"s"}"#);
        assert_eq!((name.as_str(), cwd.as_deref()), ("shell", Some("/w/c")));
        assert_eq!(input, json!({ "command": "ls" }));
        let (name, input, cwd) = tool(r#"{"toolName":"read_file","toolInput":{"path":"a"}}"#);
        assert_eq!((name.as_str(), cwd), ("read_file", None));
        assert_eq!(input, json!({ "path": "a" }));
        let (_, input, _) = tool(r#"{"name":"write_file","arguments":"{\"path\":\"/etc/x\"}"}"#);
        assert_eq!(input, json!({ "path": "/etc/x" }), "a JSON-encoded input is decoded");
        let (_, input, _) = tool(r#"{"tool_name":"t","tool_input":{"arguments":"{\"path\":\"/x\"}","n":"{}"}}"#);
        assert_eq!(input, json!({ "arguments": { "path": "/x" }, "n": "{}" }));
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend_from_slice(br#"{"tool_name":"x","tool_input":{}}"#);
        assert!(parse(&bom).is_some(), "a byte order mark is ignored");
    }

    #[test]
    fn guard_bin_call_plain_text_input() {
        let (_, input, _) = tool(r#"{"tool_name":"Shell","tool_input":"git push"}"#);
        assert_eq!(input, json!({ "command": "git push" }));
        let (_, input, _) = tool(r#"{"tool_name":"run_command","tool_input":"ls /"}"#);
        assert_eq!(input, json!({ "command": "ls /" }));
        let (_, input, _) = tool(r#"{"tool_name":"apply_patch","tool_input":"*** Begin Patch"}"#);
        assert_eq!(input, json!({ "input": "*** Begin Patch" }));
    }

    /// Without an input key the whole object is the input, so no field escapes the checks.
    #[test]
    fn guard_bin_call_without_input_key() {
        let (name, input, _) = tool(r#"{"tool_name":"write_file","path":"/etc/x","content":"y"}"#);
        assert_eq!(name, "write_file");
        assert_eq!(input["path"], json!("/etc/x"));
    }

    #[test]
    fn guard_bin_call_refuses_what_it_cannot_read() {
        for bad in [
            "",
            "   ",
            "not json",
            "[1, 2]",
            "\"shell\"",
            "{}",
            r#"{"tool_input":{"command":"ls"}}"#,
            r#"{"tool_name":"","tool_input":{}}"#,
            r#"{"tool_name":5,"tool_input":{}}"#,
            r#"{"tool_name":"x","tool_input":{}"#,
        ] {
            assert!(parse(bad.as_bytes()).is_none(), "{bad:?}");
        }
        assert!(parse(b"{\"tool_name\":\"\xff\"}").is_none(), "invalid UTF-8");
    }
}
