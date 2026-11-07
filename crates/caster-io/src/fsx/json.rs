//! The JSON settings merge (architecture §16): `.claude/settings.json` cannot hold managed-block markers, so a
//! fragment is merged key by key and every addition is journaled as a `JsonEdit` that `json_unmerge` removes.

use caster_contracts::adopt::JsonEdit;
use caster_contracts::{CasterError, ErrorCode};
use serde::Serialize;
use serde_json::{Map, Value};

/// Merges a JSON fragment into a settings file's text and journals each edit. Refuses a file with comments, or
/// one that does not re-serialise identically.
///
/// Objects merge recursively; a key is added only when absent (an existing scalar is never changed); an array
/// entry is appended only when no equal entry exists. Key order is kept and the output uses the file's own
/// indentation, line ending and final newline. Empty text counts as `{}`. Each `JsonEdit` holds a JSON pointer
/// and the exact value added; an array entry's pointer ends in `/-`. `JsonEdit::file` is left empty for the
/// caller to fill. A refusal is `TXN_CONFLICT`: the caller prints the entries to add by hand.
pub fn json_merge(text: &str, fragment: &Value) -> Result<(String, Vec<JsonEdit>), CasterError> {
    let Value::Object(frag) = fragment else {
        return Err(refuse("the fragment is not a JSON object"));
    };
    let (mut root, style) = parse_settings(text)?;
    let mut edits = Vec::new();
    merge_into(&mut root, frag, "", &mut edits);
    if edits.is_empty() {
        return Ok((text.to_string(), edits));
    }
    Ok((style.render(&Value::Object(root)), edits))
}

/// Removes exactly the journaled edits.
///
/// An edit is removed only while its value is still present and unchanged; an entry the user changed or
/// removed is left alone. Edits are undone newest first, so a merge followed by its unmerge gives back the
/// original bytes. The same refusals as [`json_merge`] apply when there is anything to remove.
pub fn json_unmerge(text: &str, edits: &[JsonEdit]) -> Result<String, CasterError> {
    if edits.is_empty() {
        return Ok(text.to_string());
    }
    let (root, style) = parse_settings(text)?;
    let mut root = Value::Object(root);
    let mut changed = false;
    for e in edits.iter().rev() {
        changed |= remove_edit(&mut root, e);
    }
    if !changed {
        return Ok(text.to_string());
    }
    Ok(style.render(&root))
}

/// How a settings file is laid out, so a rewrite keeps it.
struct Style {
    indent: Vec<u8>,
    crlf: bool,
    final_newline: bool,
}

impl Style {
    fn render(&self, v: &Value) -> String {
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(&self.indent);
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        v.serialize(&mut ser).expect("a JSON value always serialises");
        let mut s = String::from_utf8(buf).expect("serde_json writes UTF-8");
        if self.crlf {
            s = s.replace('\n', "\r\n");
        }
        if self.final_newline {
            s.push_str(if self.crlf { "\r\n" } else { "\n" });
        }
        s
    }
}

fn refuse(why: &str) -> CasterError {
    CasterError::new(ErrorCode::TxnConflict, format!("settings file left unchanged: {why}"))
}

/// Parses a settings file and checks that writing it back changes nothing but the merged entries.
fn parse_settings(text: &str) -> Result<(Map<String, Value>, Style), CasterError> {
    if text.trim().is_empty() {
        let style = Style {
            indent: b"  ".to_vec(),
            crlf: false,
            final_newline: true,
        };
        return Ok((Map::new(), style));
    }
    if has_comments(text) {
        return Err(refuse("it has comments"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| refuse("it does not parse as JSON"))?;
    let Value::Object(root) = value else {
        return Err(refuse("its top level is not an object"));
    };
    let crlf = text.contains("\r\n");
    let final_newline = text.ends_with('\n');
    let style = Style {
        indent: detect_indent(text),
        crlf,
        final_newline,
    };
    let again = style.render(&Value::Object(root.clone()));
    if again != text {
        return Err(refuse("it does not re-serialise identically"));
    }
    Ok((root, style))
}

/// Whether the text has a `//` or `/*` comment outside strings.
fn has_comments(text: &str) -> bool {
    let b = text.as_bytes();
    let mut in_str = false;
    let mut i = 0;
    while i < b.len() {
        match (in_str, b[i]) {
            (true, b'\\') => i += 1,
            (true, b'"') => in_str = false,
            (false, b'"') => in_str = true,
            (false, b'/') if matches!(b.get(i + 1), Some(b'/') | Some(b'*')) => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// The indentation of the first indented line: one level of the file's own style (two spaces when flat).
fn detect_indent(text: &str) -> Vec<u8> {
    text.lines()
        .skip(1)
        .find(|l| !l.trim().is_empty() && l.starts_with([' ', '\t']))
        .map(|l| l.as_bytes()[..l.len() - l.trim_start().len()].to_vec())
        .unwrap_or_else(|| b"  ".to_vec())
}

/// A JSON pointer token (RFC 6901).
fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

fn edit(pointer: String, value: &Value) -> JsonEdit {
    let mut e = JsonEdit::default();
    e.pointer = pointer;
    e.value = value.clone();
    e
}

fn merge_into(target: &mut Map<String, Value>, frag: &Map<String, Value>, at: &str, edits: &mut Vec<JsonEdit>) {
    for (k, fv) in frag {
        let pointer = format!("{at}/{}", escape(k));
        match (target.get_mut(k), fv) {
            (None, _) => {
                target.insert(k.clone(), fv.clone());
                edits.push(edit(pointer, fv));
            }
            (Some(Value::Object(t)), Value::Object(f)) => merge_into(t, f, &pointer, edits),
            (Some(Value::Array(t)), Value::Array(f)) => {
                for entry in f {
                    if !t.contains(entry) {
                        t.push(entry.clone());
                        edits.push(edit(format!("{pointer}/-"), entry));
                    }
                }
            }
            // A scalar that exists, or a value of another type: the user's value stays.
            _ => {}
        }
    }
}

/// Removes one journaled edit while it is present and unchanged; true when something was removed.
fn remove_edit(root: &mut Value, e: &JsonEdit) -> bool {
    let Some((parent, last)) = e.pointer.rsplit_once('/') else {
        return false;
    };
    let Some(container) = root.pointer_mut(parent) else {
        return false;
    };
    if last == "-" {
        let Value::Array(items) = container else {
            return false;
        };
        match items.iter().rposition(|x| *x == e.value) {
            Some(i) => {
                items.remove(i);
                true
            }
            None => false,
        }
    } else {
        let Value::Object(map) = container else {
            return false;
        };
        let key = unescape(last);
        if map.get(&key) == Some(&e.value) {
            map.shift_remove(&key);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SETTINGS: &str = "{\n  \"model\": \"x\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ],\n    \"deny\": [\n      \"Read(~/.ssh/**)\"\n    ]\n  }\n}\n";

    fn fragment() -> Value {
        json!({
            "permissions": {"deny": ["Read(~/.ssh/**)", "Bash(git push *)"], "ask": ["Bash(rm *)"]},
            "env": {"AUTO_COMPACT_WINDOW": "200000"},
            "model": "y"
        })
    }

    #[test]
    fn io_json_merge_round_trip_is_byte_identical() {
        let (merged, edits) = json_merge(SETTINGS, &fragment()).unwrap();
        let pointers: Vec<&str> = edits.iter().map(|e| e.pointer.as_str()).collect();
        assert_eq!(pointers, ["/permissions/deny/-", "/permissions/ask", "/env"]);
        let v: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(v["model"], "x", "an existing scalar is kept");
        assert_eq!(v["permissions"]["deny"], json!(["Read(~/.ssh/**)", "Bash(git push *)"]));
        assert!(
            merged.starts_with("{\n  \"model\""),
            "indentation and order kept:\n{merged}"
        );
        assert_eq!(
            json_merge(&merged, &fragment()).unwrap().1.len(),
            0,
            "a second merge adds nothing"
        );
        assert_eq!(json_unmerge(&merged, &edits).unwrap(), SETTINGS);
    }

    #[test]
    fn io_json_merge_keeps_tabs_crlf_and_missing_newline() {
        let text = "{\r\n\t\"a\": 1\r\n}";
        let (merged, edits) = json_merge(text, &json!({"b": [true]})).unwrap();
        assert_eq!(merged, "{\r\n\t\"a\": 1,\r\n\t\"b\": [\r\n\t\ttrue\r\n\t]\r\n}");
        assert_eq!(json_unmerge(&merged, &edits).unwrap(), text);
    }

    #[test]
    fn io_json_merge_into_empty_text() {
        let (merged, edits) = json_merge("", &json!({"a": {"b": 1}})).unwrap();
        assert_eq!(merged, "{\n  \"a\": {\n    \"b\": 1\n  }\n}\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(json_unmerge(&merged, &edits).unwrap(), "{}\n");
    }

    #[test]
    fn io_json_merge_refuses_comments_and_reformatting() {
        let commented = "{\n  // mine\n  \"a\": 1\n}\n";
        assert_eq!(
            json_merge(commented, &fragment()).unwrap_err().code,
            ErrorCode::TxnConflict
        );
        let block = "{\n  /* mine */ \"a\": 1\n}\n";
        assert!(json_merge(block, &fragment()).is_err());
        let compact = "{\"a\": 1, \"b\": 2}\n";
        let e = json_merge(compact, &fragment()).unwrap_err();
        assert!(e.message.contains("re-serialise"), "{}", e.message);
        assert!(json_merge("{\"a\": 1,}", &fragment()).is_err(), "trailing comma");
        assert!(json_merge("[1]", &fragment()).is_err(), "not an object");
        let slashes_in_strings = "{\n  \"url\": \"https://x/y\"\n}\n";
        assert!(json_merge(slashes_in_strings, &json!({"z": 1})).is_ok());
    }

    #[test]
    fn io_json_unmerge_leaves_changed_entries() {
        let (merged, edits) = json_merge(SETTINGS, &fragment()).unwrap();
        let mut v: Value = serde_json::from_str(&merged).unwrap();
        v["env"]["AUTO_COMPACT_WINDOW"] = json!("1");
        let edited = serde_json::to_string_pretty(&v).unwrap() + "\n";
        let out = json_unmerge(&edited, &edits).unwrap();
        let after: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(after["env"]["AUTO_COMPACT_WINDOW"], "1", "a changed entry stays");
        assert!(after["permissions"].get("ask").is_none());
        assert_eq!(after["permissions"]["deny"], json!(["Read(~/.ssh/**)"]));
    }

    #[test]
    fn io_json_pointer_tokens_escape() {
        let (merged, edits) = json_merge("{}", &json!({"a/b": {"c~d": 1}})).unwrap();
        assert_eq!(edits[0].pointer, "/a~1b");
        assert_eq!(json_unmerge(&merged, &edits).unwrap(), "{}");
    }
}
