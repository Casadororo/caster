//! The schema profiles of the tool listing (architecture §9).
//!
//! - **Full**: the schemars schemas as they are (draft 2020-12), with an object root.
//! - **Compact** (the default), for the input schema: no annotation (`$schema`, `title`, `description`,
//!   `examples`, `$comment`, `format`) anywhere; no default that only restates the zero value every argument
//!   gets anyway (`null`, `false`, `0`, `""`, `[]`, `{}`); no `null` alternative on an optional argument, which is
//!   optional because it is not `required`; `$defs` inlined where they are not recursive; and enums written as
//!   `oneOf` of documented constants become one `enum`. Every argument the full schema accepts, except an
//!   explicit `null`, the compact one accepts too, and the server still reads an explicit `null` as absent.
//! - **Compact**, for the output schema: an object that names each top-level property once, under `required` when
//!   every result carries it and under `properties` otherwise; every result that matches the full schema also
//!   matches it. The full profile carries the types; the compact listing keeps the default families under their
//!   token budget (architecture §9).

use serde_json::{Map, Value, json};

/// Keywords whose value is a map of name to schema.
const SCHEMA_MAPS: &[&str] = &[
    "properties",
    "$defs",
    "definitions",
    "patternProperties",
    "dependentSchemas",
];
/// Keywords whose value is one schema.
const SCHEMA_ONE: &[&str] = &[
    "items",
    "additionalProperties",
    "unevaluatedProperties",
    "unevaluatedItems",
    "contains",
    "propertyNames",
    "not",
    "if",
    "then",
    "else",
];
/// Keywords whose value is a list of schemas.
const SCHEMA_LISTS: &[&str] = &["anyOf", "oneOf", "allOf", "prefixItems"];
/// Annotation keywords the compact profile drops everywhere.
const DROPPED: &[&str] = &["$schema", "title", "description", "examples", "$comment", "format"];
/// The local `$ref` prefix schemars writes.
const DEFS_REF: &str = "#/$defs/";

/// How deep `$ref` chains are followed when the output shape is computed.
const MAX_REF_DEPTH: usize = 8;

/// The compact form of an input schema.
pub(crate) fn compact_input(full: &Value) -> Value {
    let mut v = full.clone();
    inline_defs(&mut v);
    compact_node(&mut v);
    ensure_object_root(v)
}

/// The full form of an input schema, with an object root as MCP requires.
pub(crate) fn full_input(full: &Value) -> Value {
    ensure_object_root(full.clone())
}

/// The compact form of an output schema: the top-level property names, the ones every result carries under
/// `required` and the others under `properties`; `None` when the output is not an object.
pub(crate) fn compact_output(full: &Value) -> Option<Value> {
    let root = full.as_object()?;
    let defs = root.get("$defs");
    if types(full, defs, 0)? != ["object"] {
        return None;
    }
    let required: Vec<&str> = root
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("type".into(), json!("object"));
    if let Some(Value::Object(props)) = root.get("properties") {
        let names: Map<String, Value> = props
            .keys()
            .filter(|k| !required.contains(&k.as_str()))
            .map(|k| (k.clone(), json!({})))
            .collect();
        if !names.is_empty() {
            out.insert("properties".into(), Value::Object(names));
        }
    }
    if !required.is_empty() {
        out.insert("required".into(), json!(required));
    }
    Some(Value::Object(out))
}

/// The full form of an output schema, or `None` when the output is not an object (MCP's `outputSchema` must
/// describe an object).
pub(crate) fn full_output(full: &Value) -> Option<Value> {
    let root = full.as_object()?;
    if types(full, root.get("$defs"), 0)? != ["object"] {
        return None;
    }
    let mut v = full.clone();
    if let Some(m) = v.as_object_mut() {
        m.entry("type").or_insert_with(|| json!("object"));
    }
    Some(v)
}

/// Sets an input schema's `required` to the `names` it declares as properties (none: the key is removed).
pub(crate) fn set_required(schema: &mut Value, names: &[String]) {
    let declared: Vec<Value> = {
        let props = schema.get("properties").and_then(Value::as_object);
        names
            .iter()
            .filter(|n| props.is_some_and(|p| p.contains_key(n.as_str())))
            .map(|n| json!(n))
            .collect()
    };
    if let Some(m) = schema.as_object_mut() {
        if declared.is_empty() {
            m.remove("required");
        } else {
            m.insert("required".into(), Value::Array(declared));
        }
    }
}

/// Whether an input schema takes `cursor` and `limit` (a list tool, architecture §9).
pub(crate) fn is_list_input(schema: &Value) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("cursor") && p.contains_key("limit"))
}

/// The argument names an input schema declares, in schema order.
pub(crate) fn argument_names(schema: &Value) -> Vec<String> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.keys().cloned().collect())
        .unwrap_or_default()
}

/// The first argument the input schema does not declare, when the schema lists its properties and does not
/// allow others.
pub(crate) fn unknown_argument(schema: &Value, args: &Map<String, Value>) -> Option<String> {
    let props = schema.get("properties")?.as_object()?;
    if matches!(
        schema.get("additionalProperties"),
        Some(Value::Bool(true)) | Some(Value::Object(_))
    ) {
        return None;
    }
    args.keys().find(|k| !props.contains_key(*k)).cloned()
}

fn ensure_object_root(v: Value) -> Value {
    match v {
        Value::Object(mut m) => {
            let is_object = match m.get("type") {
                Some(Value::String(t)) => t == "object",
                None => true,
                _ => false,
            };
            if is_object {
                m.insert("type".into(), json!("object"));
                Value::Object(m)
            } else {
                json!({"type": "object"})
            }
        }
        _ => json!({"type": "object"}),
    }
}

/// Replaces each local `$ref` with the definition it names, keeping the referring node's own keywords, and drops
/// `$defs` when nothing refers to it any more. A recursive definition keeps its `$ref`, and then `$defs` stays.
fn inline_defs(root: &mut Value) {
    let Some(Value::Object(defs)) = root.as_object_mut().and_then(|m| m.remove("$defs")) else {
        return;
    };
    let mut kept = false;
    let mut stack = Vec::new();
    inline_node(root, &defs, &mut stack, &mut kept);
    if kept && let Some(m) = root.as_object_mut() {
        m.insert("$defs".into(), Value::Object(defs));
    }
}

fn inline_node(v: &mut Value, defs: &Map<String, Value>, stack: &mut Vec<String>, kept: &mut bool) {
    let Value::Object(m) = v else {
        return;
    };
    // The node's own subschemas first: the definition merged below is already processed, under the stack that
    // keeps a recursive one from expanding forever.
    for_each_subschema(m, |child| inline_node(child, defs, stack, kept));
    let Some(Value::String(r)) = m.get("$ref") else {
        return;
    };
    let name = r.strip_prefix(DEFS_REF).unwrap_or_default().to_string();
    match defs.get(&name) {
        Some(Value::Object(def)) if !stack.contains(&name) => {
            let mut inlined = Value::Object(def.clone());
            stack.push(name);
            inline_node(&mut inlined, defs, stack, kept);
            stack.pop();
            m.remove("$ref");
            if let Value::Object(d) = inlined {
                for (k, val) in d {
                    m.entry(k).or_insert(val);
                }
            }
        }
        _ => *kept = true,
    }
}

/// Calls `f` on every schema directly under a schema node.
fn for_each_subschema(m: &mut Map<String, Value>, mut f: impl FnMut(&mut Value)) {
    for (k, child) in m.iter_mut() {
        if SCHEMA_MAPS.contains(&k.as_str()) {
            if let Value::Object(map) = child {
                map.values_mut().for_each(&mut f);
            }
        } else if SCHEMA_ONE.contains(&k.as_str()) {
            f(child);
        } else if SCHEMA_LISTS.contains(&k.as_str())
            && let Value::Array(list) = child
        {
            list.iter_mut().for_each(&mut f);
        }
    }
}

/// Compacts one input schema node and the schemas under it.
fn compact_node(v: &mut Value) {
    let Value::Object(m) = v else {
        return;
    };
    for k in DROPPED {
        m.remove(*k);
    }
    for_each_subschema(m, compact_node);
    if m.get("default").is_some_and(is_zero_value) {
        m.remove("default");
    }
    strip_null(m);
    collapse_enum(m);
}

/// `null`, `false`, `0`, `""`, `[]` or `{}`: what a `#[serde(default)]` input holds when the argument is absent.
fn is_zero_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// Drops the `null` alternative of an optional argument: `"type": ["string", "null"]` becomes `"string"`, and
/// `anyOf: [S, {"type": "null"}]` becomes `S`.
fn strip_null(m: &mut Map<String, Value>) {
    if let Some(Value::Array(types)) = m.get_mut("type")
        && types.len() > 1
    {
        types.retain(|t| t != "null");
        if types.len() == 1 {
            let only = types.remove(0);
            m.insert("type".into(), only);
        }
    }
    for key in ["anyOf", "oneOf"] {
        let Some(Value::Array(branches)) = m.get_mut(key) else {
            continue;
        };
        let nulls = branches.iter().filter(|b| is_null_schema(b)).count();
        if nulls == 0 || nulls == branches.len() {
            continue;
        }
        branches.retain(|b| !is_null_schema(b));
        if branches.len() == 1
            && let Value::Object(only) = branches.remove(0)
        {
            m.remove(key);
            for (k, val) in only {
                m.entry(k).or_insert(val);
            }
        }
    }
    if let Some(Value::Array(values)) = m.get_mut("enum")
        && values.len() > 1
    {
        values.retain(|v| !v.is_null());
    }
}

fn is_null_schema(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("null"))
}

/// `{"oneOf": [{"type": "string", "const": "a"}, {"type": "string", "enum": ["b", "c"]}]}` becomes
/// `{"type": "string", "enum": ["a", "b", "c"]}`: branches that only list values, all of one type.
fn collapse_enum(m: &mut Map<String, Value>) {
    for key in ["oneOf", "anyOf"] {
        let Some(Value::Array(branches)) = m.get(key) else {
            continue;
        };
        let mut ty: Option<&Value> = None;
        let mut values = Vec::new();
        for b in branches {
            let Some(o) = b.as_object() else { return };
            if o.keys().any(|k| !matches!(k.as_str(), "const" | "enum" | "type")) {
                return;
            }
            match (o.get("const"), o.get("enum")) {
                (Some(c), None) => values.push(c.clone()),
                (None, Some(Value::Array(e))) => values.extend(e.iter().cloned()),
                _ => return,
            }
            match (ty, o.get("type")) {
                (_, None) => {}
                (None, Some(t)) => ty = Some(t),
                (Some(a), Some(b)) if a == b => {}
                _ => return,
            }
        }
        if values.is_empty() {
            return;
        }
        let ty = ty.cloned();
        m.remove(key);
        if let Some(t) = ty {
            m.insert("type".into(), t);
        }
        m.insert("enum".into(), Value::Array(values));
        return;
    }
}

/// The JSON types a schema admits, following local `$ref`s and unions; `None` when they cannot be told.
fn types(s: &Value, defs: Option<&Value>, depth: usize) -> Option<Vec<String>> {
    if depth > MAX_REF_DEPTH {
        return None;
    }
    let m = s.as_object()?;
    if let Some(t) = m.get("type") {
        return match t {
            Value::String(t) => Some(vec![t.clone()]),
            Value::Array(ts) => ts.iter().map(|t| t.as_str().map(str::to_string)).collect(),
            _ => None,
        };
    }
    if let Some(Value::String(r)) = m.get("$ref") {
        let name = r.strip_prefix(DEFS_REF)?;
        return types(defs?.get(name)?, defs, depth + 1);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(branches)) = m.get(key) {
            let mut all: Vec<String> = Vec::new();
            for b in branches {
                for t in types(b, defs, depth + 1)? {
                    if !all.contains(&t) {
                        all.push(t);
                    }
                }
            }
            return Some(all);
        }
    }
    if let Some(Value::Array(parts)) = m.get("allOf")
        && parts.len() == 1
    {
        return types(&parts[0], defs, depth + 1);
    }
    if let Some(Value::Array(values)) = m.get("enum") {
        let mut all: Vec<String> = Vec::new();
        for v in values {
            let t = json_type(v).to_string();
            if !all.contains(&t) {
                all.push(t);
            }
        }
        return Some(all);
    }
    m.get("const").map(|c| vec![json_type(c).to_string()])
}

fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Input",
            "description": "The root.",
            "type": "object",
            "properties": {
                "title": {"description": "A property named title.", "type": "string", "examples": ["x"]},
                "stage": {"anyOf": [{"$ref": "#/$defs/Stage"}, {"type": "null"}]},
                "mode": {"oneOf": [
                    {"type": "string", "const": "full", "description": "All of it."},
                    {"type": "string", "const": "spike", "description": "A spike."}
                ]},
                "n": {"type": "integer", "format": "uint32", "minimum": 0, "default": 3}
            },
            "$defs": {"Stage": {"description": "A stage.", "type": "string", "enum": ["planned", "merged"]}}
        })
    }

    #[test]
    fn compact_input_keeps_property_names_and_drops_annotations() {
        let c = compact_input(&sample());
        assert!(c.get("description").is_none() && c.get("$schema").is_none() && c.get("title").is_none());
        // A property called `title` is data, not the `title` keyword.
        assert_eq!(c["properties"]["title"], json!({"type": "string"}));
        assert_eq!(
            c["properties"]["mode"],
            json!({"type": "string", "enum": ["full", "spike"]})
        );
        assert_eq!(
            c["properties"]["n"],
            json!({"type": "integer", "minimum": 0, "default": 3})
        );
        // The optional `stage` loses its null alternative, and its definition is inlined.
        assert_eq!(
            c["properties"]["stage"],
            json!({"type": "string", "enum": ["planned", "merged"]})
        );
        assert!(c.get("$defs").is_none());
    }

    #[test]
    fn compact_input_drops_zero_defaults_and_merges_enum_branches() {
        let full = json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "default": ""},
                "all": {"type": "boolean", "default": false},
                "limit": {"type": ["integer", "null"], "format": "uint32", "minimum": 0, "default": null},
                "picks": {"type": "array", "items": {"type": "string"}, "default": []},
                "by": {"$ref": "#/$defs/By", "default": "role"},
                "decision": {"$ref": "#/$defs/Decision", "default": "fix"}
            },
            "$defs": {
                "By": {"type": "string", "enum": ["role", "category"]},
                "Decision": {"oneOf": [
                    {"type": "string", "enum": ["fix", "later"]},
                    {"type": "string", "const": "no_change", "description": "No change."}
                ]}
            }
        });
        let c = compact_input(&full);
        assert_eq!(
            c["properties"],
            json!({
                "id": {"type": "string"},
                "all": {"type": "boolean"},
                "limit": {"type": "integer", "minimum": 0},
                "picks": {"type": "array", "items": {"type": "string"}},
                "by": {"type": "string", "enum": ["role", "category"], "default": "role"},
                "decision": {"type": "string", "enum": ["fix", "later", "no_change"], "default": "fix"}
            })
        );
        assert!(c.get("$defs").is_none());
    }

    #[test]
    fn compact_input_keeps_recursive_definitions() {
        let full = json!({
            "type": "object",
            "properties": {"tree": {"$ref": "#/$defs/Node"}},
            "$defs": {"Node": {"type": "object", "properties": {
                "kids": {"type": "array", "items": {"$ref": "#/$defs/Node"}}
            }}}
        });
        let c = compact_input(&full);
        assert_eq!(
            c["properties"]["tree"]["properties"]["kids"]["items"],
            json!({"$ref": "#/$defs/Node"})
        );
        assert!(c["$defs"]["Node"].is_object());
    }

    #[test]
    fn compact_output_keeps_the_top_level_names() {
        let c = compact_output(&sample()).unwrap();
        assert_eq!(
            c,
            json!({"type": "object", "properties": {"title": {}, "stage": {}, "mode": {}, "n": {}}})
        );
        // A property every result carries is named once, under `required`.
        let required = json!({"type": "object", "properties": {"a": {"type": "string"}, "b": {}}, "required": ["a"]});
        assert_eq!(
            compact_output(&required).unwrap(),
            json!({"type": "object", "properties": {"b": {}}, "required": ["a"]})
        );
        // An untagged union of objects is an object.
        let union = json!({"anyOf": [{"$ref": "#/$defs/A"}, {"type": "object"}], "$defs": {"A": {"type": "object"}}});
        assert_eq!(compact_output(&union).unwrap(), json!({"type": "object"}));
        assert!(compact_output(&json!({"type": "array"})).is_none());
        assert!(full_output(&json!({"type": "string"})).is_none());
    }

    #[test]
    fn unknown_arguments_are_named() {
        let s = sample();
        let args = |v: Value| v.as_object().cloned().unwrap();
        assert_eq!(unknown_argument(&s, &args(json!({"title": "x", "n": 1}))), None);
        assert_eq!(unknown_argument(&s, &args(json!({"titel": "x"}))), Some("titel".into()));
        assert_eq!(argument_names(&s), ["title", "stage", "mode", "n"]);
        let open = json!({"type": "object", "properties": {}, "additionalProperties": true});
        assert_eq!(unknown_argument(&open, &args(json!({"x": 1}))), None);
        assert_eq!(
            unknown_argument(&json!({"type": "object"}), &args(json!({"x": 1}))),
            None
        );
    }

    #[test]
    fn list_inputs_take_cursor_and_limit() {
        assert!(is_list_input(&json!({"properties": {"cursor": {}, "limit": {}}})));
        assert!(!is_list_input(&json!({"properties": {"limit": {}}})));
    }
}
