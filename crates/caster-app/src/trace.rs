//! The IPC trace (docs/design/ui.md §5): every command result and emitted event, with no owner text or secrets.

use crate::ipc::types::TraceEntry;
use crate::paths::AppPaths;
use crate::state::AppCore;
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::Runtime;
use tauri::ipc::{Invoke, InvokeBody, InvokeMessage};

pub const IPC_LOG_MAX: u64 = 5 * 1024 * 1024;
const RING_MAX: usize = 500;
const STRING_MAX: usize = 200;

/// Tauri's generated dispatch, with the command future's response observed before it reaches the resolver.
#[macro_export]
macro_rules! generate_handler {
    ($($command:ident($($arg:ident),* $(,)?)),* $(,)?) => {{
        move |__tauri_invoke__: ::tauri::ipc::Invoke<R>, __caster_core__: &Arc<AppCore>| {
            let __tauri_cmd__ = __tauri_invoke__.message.command();
            $(
                if __tauri_cmd__ == stringify!($command) {
                    #[allow(unused_imports)]
                    use ::tauri::ipc::private::*;
                    let __caster_call__ = $crate::trace::begin(__caster_core__, &__tauri_invoke__.message);
                    let ::tauri::ipc::Invoke {
                        message: __tauri_message__,
                        resolver: __tauri_resolver__,
                        acl: __tauri_acl__,
                    } = __tauri_invoke__;
                    __tauri_resolver__.respond_async_serialized(async move {
                        let result = $crate::commands::$command($(
                            ::tauri::ipc::CommandArg::from_command(::tauri::ipc::CommandItem {
                                plugin: ::core::option::Option::None,
                                name: stringify!($command),
                                key: stringify!($arg),
                                message: &__tauri_message__,
                                acl: &__tauri_acl__,
                            })?
                        ),*);
                        let kind = (&result).async_kind();
                        let response = kind.future(result).await;
                        $crate::trace::finish(__caster_call__, &response);
                        response
                    });
                    return true;
                }
            )*
            false
        }
    }};
}

pub use generate_handler;

/// Gives the generated handler the shared state without changing Tauri's builder signature.
pub fn handler<R: Runtime, F>(core: Arc<AppCore>, inner: F) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static
where
    F: Fn(Invoke<R>, &Arc<AppCore>) -> bool + Send + Sync + 'static,
{
    move |invoke| inner(invoke, &core)
}

pub struct Call {
    core: Arc<AppCore>,
    entry: TraceEntry,
    started: Instant,
}

/// Starts a command record. Raw IPC bodies are parsed when possible; binary bodies are never copied into the log.
pub fn begin<R: Runtime>(core: &Arc<AppCore>, message: &InvokeMessage<R>) -> Call {
    let args = match message.payload() {
        InvokeBody::Json(v) => redacted_args(message.command(), v),
        InvokeBody::Raw(_) => Value::Null,
    };
    Call {
        core: core.clone(),
        entry: TraceEntry {
            at: Utc::now(),
            command: message.command().to_string(),
            args,
            ..TraceEntry::default()
        },
        started: Instant::now(),
    }
}

fn complete(call: Call, ok: bool, error: Option<String>) {
    let mut entry = call.entry;
    entry.duration_ms = u64::try_from(call.started.elapsed().as_millis()).unwrap_or(u64::MAX);
    entry.ok = ok;
    entry.error = error;
    call.core.trace(entry);
}

/// Records the actual IPC response, including argument parsing failures and errors from async commands.
pub fn finish(call: Call, response: &Result<tauri::ipc::InvokeResponseBody, tauri::ipc::InvokeError>) {
    let error = response
        .as_ref()
        .err()
        .map(|e| e.0.get("code").and_then(Value::as_str).unwrap_or("IPC").to_string());
    complete(call, response.is_ok(), error);
}

/// Traces a headless command call, so `--dump-ipc` exercises the same redaction and diagnostics path.
pub fn run<T>(
    core: &AppCore,
    command: &str,
    args: Value,
    f: impl FnOnce() -> Result<T, caster_contracts::CasterError>,
) -> Result<T, caster_contracts::CasterError> {
    let started = Instant::now();
    let response = f();
    let error = response.as_ref().err().map(|e| {
        serde_json::to_value(e.code)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "IPC".to_string())
    });
    core.trace(TraceEntry {
        at: Utc::now(),
        command: command.to_string(),
        args: redacted_args(command, &args),
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ok: response.is_ok(),
        error,
        event: false,
    });
    response
}

#[derive(Default)]
pub struct Trace {
    entries: VecDeque<TraceEntry>,
}

/// Appends to the ring and file as one critical section, so concurrent commands cannot interleave a rotation.
pub fn record(paths: &AppPaths, trace: &Mutex<Trace>, entry: TraceEntry) {
    let mut trace = crate::projects::lock(trace);
    append(paths, &entry);
    if trace.entries.len() == RING_MAX {
        trace.entries.pop_front();
    }
    trace.entries.push_back(entry);
}

/// The latest `limit` records, errors before successes and otherwise oldest to newest.
pub fn recent(trace: &Mutex<Trace>, limit: usize) -> Vec<TraceEntry> {
    let trace = crate::projects::lock(trace);
    let skip = trace.entries.len().saturating_sub(limit);
    let mut entries: Vec<_> = trace.entries.iter().skip(skip).cloned().collect();
    entries.sort_by_key(|e| e.ok);
    entries
}

fn append(paths: &AppPaths, entry: &TraceEntry) {
    let path = paths.ipc_log();
    let _ = std::fs::create_dir_all(&paths.root);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > IPC_LOG_MAX) {
        let previous = path.with_extension("log.1");
        let _ = std::fs::remove_file(&previous);
        let _ = std::fs::rename(&path, previous);
    }
    crate::paths::note_written(&path);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path)
        && let Ok(line) = serde_json::to_string(entry)
    {
        let line = caster_formats::secrets::redact(&line);
        let _ = file.write_all(line.as_bytes());
        let _ = file.write_all(b"\n");
    }
}

fn redacted_args(command: &str, body: &Value) -> Value {
    let free_text = |name: &str| {
        crate::ipc::manifest::COMMAND_SPECS
            .iter()
            .find(|c| c.name == command)
            .and_then(|c| c.args.iter().find(|a| a.name == name))
            .is_some_and(|a| {
                matches!(
                    a.ty,
                    crate::ipc::manifest::ArgType::Str(
                        crate::ipc::manifest::Input::Answer
                            | crate::ipc::manifest::Input::Reason
                            | crate::ipc::manifest::Input::Note
                            | crate::ipc::manifest::Input::Message
                    )
                )
            })
    };
    fn clean(v: &Value, text: bool, free_text: &impl Fn(&str) -> bool) -> Value {
        match v {
            Value::String(s) if text => json!({"chars": s.chars().count()}),
            Value::String(s) => {
                let clean = caster_formats::secrets::redact(s);
                Value::String(clean.chars().take(STRING_MAX).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(|v| clean(v, false, free_text)).collect()),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, v)| {
                        let owner_text = free_text(k) || k == "drafts";
                        if k == "drafts" {
                            let drafts = match v {
                                Value::Object(drafts) => Value::Object(
                                    drafts
                                        .iter()
                                        .map(|(id, text)| (id.clone(), clean(text, true, free_text)))
                                        .collect(),
                                ),
                                other => clean(other, false, free_text),
                            };
                            (k.clone(), drafts)
                        } else {
                            (k.clone(), clean(v, owner_text, free_text))
                        }
                    })
                    .collect(),
            ),
            _ => v.clone(),
        }
    }
    let cleaned = clean(body, false, &free_text);
    let text = caster_formats::secrets::redact(&cleaned.to_string());
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_rotates_ipc_log_past_its_cap() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(dir.path());
        std::fs::write(paths.ipc_log(), vec![b'x'; IPC_LOG_MAX as usize + 1]).unwrap();
        record(
            &paths,
            &Mutex::new(Trace::default()),
            TraceEntry {
                command: "app_info".into(),
                ..TraceEntry::default()
            },
        );
        assert_eq!(
            std::fs::metadata(paths.ipc_log().with_extension("log.1"))
                .unwrap()
                .len(),
            IPC_LOG_MAX + 1
        );
        let current = std::fs::read_to_string(paths.ipc_log()).unwrap();
        assert!(current.contains("app_info") && current.len() < 1024, "{current}");
    }
}
