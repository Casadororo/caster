//! The IPC manifest (docs/design/app.md §3.7): the command table, the events and the JSON Schemas of the app's own
//! types, written to `ipc.json` by `caster-app --write-ipc <file>`. `cargo xtask app gen` reads it, with the
//! contract schemas it references, and writes the TypeScript of `app/src/lib/gen/`.
//!
//! The table is the single description of the IPC: a test checks that its command names are exactly
//! [`crate::command_list::COMMANDS`], in order, and that the committed `ipc.json` is current.

use crate::ipc::types::{AppInfo, Notice, ProjectsView, Settings, SettingsPatch, SmokePage, StatusChanged};
use schemars::JsonSchema;
use serde_json::{Map, Value, json};

/// What a command returns, or an event carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A caster data contract, by name (`caster.status/1`).
    Contract(&'static str),
    /// One of the app's own types, by name.
    App(&'static str),
    /// Nothing.
    Nothing,
}

/// The kind of value a string argument holds. No argument is a path, a URL, a command or a glob (§3.4, §4.4):
/// every string is one of these, checked in Rust before anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// A project ID that names a slot.
    ProjectId,
}

impl Input {
    fn as_str(self) -> &'static str {
        match self {
            Input::ProjectId => "project_id",
        }
    }
}

/// The type of one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgType {
    /// A string of one [`Input`] kind.
    Str(Input),
    /// One of the app's own types, by name.
    App(&'static str),
}

/// One argument: its Rust (snake_case) name, its type and whether it may be left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arg {
    pub name: &'static str,
    pub ty: ArgType,
    pub optional: bool,
}

/// One command of §3.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub args: &'static [Arg],
    pub returns: Shape,
    /// Whether the command waits for the owner's native confirm (acts and sends, D5a and later).
    pub confirm: bool,
    pub about: &'static str,
}

/// One event of §3.5, emitted by Rust to the main window only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventSpec {
    pub name: &'static str,
    pub payload: Shape,
    pub about: &'static str,
}

const PROJECT: Arg = Arg {
    name: "project",
    ty: ArgType::Str(Input::ProjectId),
    optional: false,
};

/// The commands, in the order of [`crate::command_list::COMMANDS`].
pub const COMMAND_SPECS: &[CommandSpec] = &[
    CommandSpec {
        name: "app_info",
        args: &[],
        returns: Shape::App("AppInfo"),
        confirm: false,
        about: "The app's version, the owner check, the settings and the user config file.",
    },
    CommandSpec {
        name: "projects_list",
        args: &[],
        returns: Shape::App("ProjectsView"),
        confirm: false,
        about: "Every project with its last card and badges.",
    },
    CommandSpec {
        name: "focus_project",
        args: &[PROJECT],
        returns: Shape::App("ProjectsView"),
        confirm: false,
        about: "Focuses a project and queues its round first.",
    },
    CommandSpec {
        name: "project_status",
        args: &[PROJECT],
        returns: Shape::Contract("caster.status/1"),
        confirm: false,
        about: "The project's last snapshot, or one computed now.",
    },
    CommandSpec {
        name: "project_refresh",
        args: &[Arg {
            name: "project",
            ty: ArgType::Str(Input::ProjectId),
            optional: true,
        }],
        returns: Shape::Nothing,
        confirm: false,
        about: "Queues a forced round for one project (every project when absent) and a quota read.",
    },
    CommandSpec {
        name: "settings_get",
        args: &[],
        returns: Shape::App("Settings"),
        confirm: false,
        about: "The app's settings.",
    },
    CommandSpec {
        name: "settings_set",
        args: &[Arg {
            name: "patch",
            ty: ArgType::App("SettingsPatch"),
            optional: false,
        }],
        returns: Shape::App("Settings"),
        confirm: false,
        about: "Changes the known settings keys and returns the settings.",
    },
    CommandSpec {
        name: "smoke_report",
        args: &[Arg {
            name: "report",
            ty: ArgType::App("SmokePage"),
            optional: false,
        }],
        returns: Shape::Nothing,
        confirm: false,
        about: "The `--smoke` self-test's report; refused outside `--smoke` mode.",
    },
];

/// The events.
pub const EVENT_SPECS: &[EventSpec] = &[
    EventSpec {
        name: "projects:changed",
        payload: Shape::App("ProjectsView"),
        about: "A project's card changed.",
    },
    EventSpec {
        name: "status:changed",
        payload: Shape::App("StatusChanged"),
        about: "The focused project's snapshot changed.",
    },
    EventSpec {
        name: "app:notice",
        payload: Shape::App("Notice"),
        about: "A background job failed or a refresh was skipped.",
    },
    EventSpec {
        name: "smoke:run",
        payload: Shape::Nothing,
        about: "`--smoke` only: the page runs its self-test and answers with `smoke_report`.",
    },
];

/// The schema of an app type returned or emitted: generated for serialisation, as the contract schemas are
/// (`caster_contracts::schema::output_schema`), so shared definitions such as `StatusCard` come out identical.
fn output<T: JsonSchema>() -> Value {
    serde_json::to_value(caster_contracts::schema::output_schema::<T>()).unwrap_or(Value::Null)
}

/// The schema of an app type the webview sends: generated for deserialisation.
fn input<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

/// Every app type of the manifest with its schema, by name.
pub fn app_schemas() -> Vec<(&'static str, Value)> {
    vec![
        ("AppInfo", output::<AppInfo>()),
        ("ProjectsView", output::<ProjectsView>()),
        ("Settings", output::<Settings>()),
        ("SettingsPatch", input::<SettingsPatch>()),
        ("StatusChanged", output::<StatusChanged>()),
        ("Notice", output::<Notice>()),
        ("SmokePage", input::<SmokePage>()),
    ]
}

fn shape(s: Shape) -> Value {
    match s {
        Shape::Contract(c) => json!({ "contract": c }),
        Shape::App(a) => json!({ "app": a }),
        Shape::Nothing => json!({ "nothing": true }),
    }
}

/// The schema of one argument: a string with its `x-input` kind, or a reference to an app type.
fn arg_schema(ty: ArgType) -> Value {
    match ty {
        ArgType::Str(kind) => json!({ "type": "string", "x-input": kind.as_str() }),
        ArgType::App(name) => json!({ "$ref": format!("#/schemas/{name}") }),
    }
}

/// `snake_case` to `camelCase`, as Tauri maps command arguments.
pub fn camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The whole manifest, as written to `ipc.json`.
pub fn manifest() -> Value {
    let commands: Vec<Value> = COMMAND_SPECS
        .iter()
        .map(|c| {
            let args: Vec<Value> = c
                .args
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "ts": camel(a.name),
                        "optional": a.optional,
                        "schema": arg_schema(a.ty),
                    })
                })
                .collect();
            json!({
                "name": c.name,
                "about": c.about,
                "args": args,
                "returns": shape(c.returns),
                "confirm": c.confirm,
            })
        })
        .collect();
    let events: Vec<Value> = EVENT_SPECS
        .iter()
        .map(|e| json!({ "name": e.name, "about": e.about, "payload": shape(e.payload) }))
        .collect();
    let mut schemas = Map::new();
    for (name, schema) in app_schemas() {
        schemas.insert(name.to_string(), schema);
    }
    json!({
        "ipc": 1,
        "commands": commands,
        "events": events,
        "schemas": schemas,
    })
}

/// The manifest as the text of `ipc.json`: pretty JSON with a final newline.
pub fn manifest_text() -> String {
    let mut s = serde_json::to_string_pretty(&manifest()).unwrap_or_default();
    s.push('\n');
    s
}
