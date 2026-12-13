//! The IPC manifest (docs/design/app.md §3.7): the command table, the events and the JSON Schemas of the app's own
//! types, written to `ipc.json` by `caster-app --write-ipc <file>`. `cargo xtask app gen` reads it, with the
//! contract schemas it references, and writes the TypeScript of `app/src/lib/gen/`.
//!
//! The table is the single description of the IPC: a test checks that its command names are exactly
//! [`crate::command_list::COMMANDS`], in order, and that the committed `ipc.json` is current.

use crate::ipc::types::{
    ActOutcome, AppInfo, Diagnostics, HistorySpan, Notice, OwnerCheck, ProjectsView, Settings, SettingsPatch,
    SmokePage, StatusChanged,
};
use caster_contracts::engine::{EngineStartOutput, EngineStopOutput};
use caster_contracts::owner::{AskAnswer, AskRelease, OwnerActOutput, QueueNote};
use caster_contracts::review::ReviewShow;
use caster_contracts::state::SliceDetail;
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
/// every string is one of these, checked in Rust before anything else. The free texts the owner writes are capped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// A project ID that names a slot.
    ProjectId,
    /// A slice ID: it parses with the project's ID grammar and is a known ID.
    SliceId,
    /// A `YYYY-MM-DD` date.
    Date,
    /// A configured owner gate.
    Gate,
    /// A check ID from the project's last doctor run.
    CheckId,
    /// An answer to a question: free text of at most 2,000 characters, secret-linted.
    Answer,
    /// A hold, go or sign-off reason: free text of at most 200 characters, secret-linted.
    Reason,
    /// A queue note: free text of at most 500 characters, secret-linted.
    Note,
    /// A request's text to a specialist: free text of at most 1,000 characters, secret-linted.
    Request,
    /// A specialist's ID or display name (`head` for the Head) in a request: at most 64 characters, resolved by the op.
    Specialist,
    /// A request's ID, `R<n>`: at most 11 characters, checked as `owner::request_number`.
    RequestId,
    /// The full commit of a protected or rebaseline refusal, as the card read it from `owner state`, or empty for a
    /// protected refusal that recorded none: at most 64 characters; the act compares it with the open refusal's and
    /// never forwards it.
    Sha,
    /// The proof jobs a machine card showed (docs/design/specialists.md §8), `<slice>@<since>` each, separated by
    /// spaces: at most 4,000 characters; the act compares them with the jobs it reads again and never forwards them.
    MachineJobs,
    /// A launcher row's opaque key (`p` and 16 hex digits): Rust maps it back to the folder it listed (§11.5).
    RowKey,
    /// A new project's folder name: 1 to 64 of `A-Z a-z 0-9 . _ -`, checked as `ProjectName` in Rust (§11.2).
    ProjectName,
    /// An engine step's ID (`<date>-<seq>-<kind>[-<slice>]`) that the project's step records list, never a path:
    /// Rust maps it to the step's stream (docs/design/engine.md §9, E4), or compares it with the proof step of a
    /// rebaseline the owner accepts (SP19.f).
    StepId,
    /// The screen whose error boundary caught a crash (`agents`, or `app` for the frame): at most 40 characters.
    Screen,
    /// A crash's error name (`TypeError`): at most 200 characters, redacted before `app.log`.
    CrashName,
    /// A crash's message: at most 2,000 characters, redacted before `app.log`.
    CrashMessage,
    /// A crash's stack or component stack: at most 8,000 characters, redacted before `app.log`.
    CrashStack,
    /// The gate command the owner typed on the Adopt step (E5a): one line of 1 to 1,000 characters, no control
    /// character, not starting with `-`, secret-linted; checked as `adopt::GateCommand` and handed to the CLI as
    /// the one argument `--verify=<text>`.
    GateCommand,
    /// The private origin's address (E5a): 1 to 300 characters, `https://host/path`, `ssh://[user@]host[:port]/path`
    /// or `user@host:path`, with no whitespace, no password, no `file:` URL or local path, never `::` (git's
    /// transport helpers), not starting with `-`, secret-linted; checked as `adopt::RemoteAddress` and handed to git
    /// after `--`.
    RemoteAddress,
    /// A proof receipt's measured commit (`subject`), a full SHA of 40 or 64 lowercase hex digits that `proof show`
    /// lists for the slice (SP15.e).
    Subject,
    /// A receipt run's evidence directory name as `proof show` lists it, or `golden`: at most 200 of
    /// `A-Z a-z 0-9 . _ @ = -`, looked up in `proof show`'s list, never joined to a path by the app (SP15.e).
    EvidenceRun,
}

impl Input {
    fn as_str(self) -> &'static str {
        match self {
            Input::ProjectId => "project_id",
            Input::SliceId => "slice_id",
            Input::Date => "date",
            Input::Gate => "gate",
            Input::CheckId => "check_id",
            Input::Answer => "answer",
            Input::Reason => "reason",
            Input::Note => "note",
            Input::Request => "request",
            Input::Specialist => "specialist",
            Input::RequestId => "request_id",
            Input::Sha => "sha",
            Input::MachineJobs => "machine_jobs",
            Input::RowKey => "row_key",
            Input::ProjectName => "project_name",
            Input::StepId => "step_id",
            Input::Screen => "screen",
            Input::CrashName => "crash_name",
            Input::CrashMessage => "crash_message",
            Input::CrashStack => "crash_stack",
            Input::GateCommand => "gate_command",
            Input::RemoteAddress => "remote_address",
            Input::Subject => "subject",
            Input::EvidenceRun => "evidence_run",
        }
    }

    /// The longest value Rust accepts, for the capped texts (§3.4 input rules).
    pub fn max_chars(self) -> Option<usize> {
        match self {
            Input::Answer => Some(crate::acts::ANSWER_MAX),
            Input::Reason => Some(crate::acts::REASON_MAX),
            Input::Note => Some(crate::acts::NOTE_MAX),
            Input::Request => Some(crate::acts::REQUEST_MAX),
            Input::Specialist => Some(crate::acts::SPECIALIST_MAX),
            Input::RequestId => Some(crate::acts::REQUEST_ID_MAX),
            Input::Sha => Some(crate::acts::SHA_MAX),
            Input::MachineJobs => Some(crate::acts::MACHINE_JOBS_MAX),
            Input::RowKey => Some(crate::launcher::ROW_KEY_LEN),
            Input::StepId => Some(crate::feed::STEP_ID_MAX),
            Input::Screen => Some(crate::diagnostics::SCREEN_MAX),
            Input::CrashName => Some(crate::diagnostics::CRASH_NAME_MAX),
            Input::CrashMessage => Some(crate::diagnostics::CRASH_MESSAGE_MAX),
            Input::CrashStack => Some(crate::diagnostics::CRASH_STACK_MAX),
            Input::ProjectName => Some(crate::launcher::ProjectName::MAX),
            Input::GateCommand => Some(crate::adopt::GateCommand::MAX),
            Input::RemoteAddress => Some(crate::adopt::RemoteAddress::MAX),
            Input::Subject => Some(64),
            Input::EvidenceRun => Some(crate::reads::RUN_MAX),
            Input::ProjectId | Input::SliceId | Input::Date | Input::Gate | Input::CheckId => None,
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

const CHECK: Arg = Arg {
    name: "check",
    ty: ArgType::Str(Input::CheckId),
    optional: false,
};

const ENGINE_STEP: Arg = Arg {
    name: "step",
    ty: ArgType::Str(Input::StepId),
    optional: false,
};

const SLICE: Arg = Arg {
    name: "id",
    ty: ArgType::Str(Input::SliceId),
    optional: false,
};

const ROW: Arg = Arg {
    name: "key",
    ty: ArgType::Str(Input::RowKey),
    optional: false,
};

const REASON: Arg = Arg {
    name: "reason",
    ty: ArgType::Str(Input::Reason),
    optional: true,
};

const ADOPT_STEP: Arg = Arg {
    name: "step",
    ty: ArgType::App("AdoptStepKind"),
    optional: false,
};

const ADOPT_LANG: Arg = Arg {
    name: "lang",
    ty: ArgType::App("OwnerLanguage"),
    optional: true,
};

const GATE_COMMAND: Arg = Arg {
    name: "verify",
    ty: ArgType::Str(Input::GateCommand),
    optional: true,
};

const REMOTE_ADDRESS: Arg = Arg {
    name: "origin",
    ty: ArgType::Str(Input::RemoteAddress),
    optional: true,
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
        name: "window_close",
        args: &[],
        returns: Shape::Nothing,
        confirm: false,
        about: "Closes the window through the close-to-tray path.",
    },
    CommandSpec {
        name: "app_quit",
        args: &[],
        returns: Shape::Nothing,
        confirm: false,
        about: "Exits the app, including its tray and watchers.",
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
    CommandSpec {
        name: "owner_state",
        args: &[PROJECT],
        returns: Shape::Contract("caster.owner.state/1"),
        confirm: false,
        about: "The hold, the gates, the protected requests and the owner's acts (registry op `owner.state`).",
    },
    CommandSpec {
        name: "questions",
        args: &[PROJECT],
        returns: Shape::Contract("caster.ask.list/1"),
        confirm: false,
        about: "The open questions, at most 200 (registry op `ask.list`).",
    },
    CommandSpec {
        name: "slice_show",
        args: &[PROJECT, SLICE],
        // CR: caster-contracts::review::Verdict. The data is `caster.slice.show/1`; see [`review_named`].
        returns: Shape::App("SliceDetail"),
        confirm: false,
        about: "One slice with its evidence, review and brief (registry op `slice.show`).",
    },
    CommandSpec {
        name: "slice_explain",
        args: &[PROJECT, SLICE],
        returns: Shape::Contract("caster.slice.explain/1"),
        confirm: false,
        about: "The evidence chain behind a slice's stage (registry op `slice.explain`).",
    },
    CommandSpec {
        name: "review_show",
        args: &[PROJECT, SLICE],
        // CR: caster-contracts::review::Verdict. The data is `caster.review.show/1`; see [`review_named`].
        returns: Shape::App("ReviewShow"),
        confirm: false,
        about: "A slice's review (registry op `review.show`).",
    },
    CommandSpec {
        name: "budget",
        args: &[PROJECT],
        returns: Shape::Contract("caster.budget/1"),
        confirm: false,
        about: "The budget verdict, the pace and the calibration (registry op `budget`).",
    },
    CommandSpec {
        name: "quota",
        args: &[
            PROJECT,
            Arg {
                name: "history",
                ty: ArgType::App("HistorySpan"),
                optional: false,
            },
        ],
        returns: Shape::Contract("caster.quota/1"),
        confirm: false,
        about: "The quota readings and their history over 90m, 24h or 7d (registry op `quota`).",
    },
    CommandSpec {
        name: "decisions",
        args: &[PROJECT],
        returns: Shape::Contract("caster.decision.list/1"),
        confirm: false,
        about: "The decisions (registry op `decision.list`).",
    },
    CommandSpec {
        name: "queue_show",
        args: &[
            PROJECT,
            Arg {
                name: "date",
                ty: ArgType::Str(Input::Date),
                optional: true,
            },
        ],
        returns: Shape::Contract("caster.queue.show/1"),
        confirm: false,
        about: "A day's queue, today when no date is given (registry op `queue.show`).",
    },
    CommandSpec {
        name: "next_actions",
        args: &[PROJECT],
        returns: Shape::Contract("caster.next/1"),
        confirm: false,
        about: "The ranked next actions, at most 10; the app shows their payloads and never runs them (registry op `next`).",
    },
    CommandSpec {
        name: "act_hold",
        args: &[PROJECT, REASON],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Puts work on hold after the native confirm (registry op `hold`, provenance app).",
    },
    CommandSpec {
        name: "act_go",
        args: &[PROJECT, REASON],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Lifts the hold after the native confirm (registry op `go`, provenance app).",
    },
    CommandSpec {
        name: "act_signoff",
        args: &[
            PROJECT,
            Arg {
                name: "gate",
                ty: ArgType::Str(Input::Gate),
                optional: false,
            },
            REASON,
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Signs off a ready owner gate after the native confirm (registry op `signoff`, provenance app).",
    },
    CommandSpec {
        name: "act_answer",
        args: &[
            PROJECT,
            Arg {
                name: "n",
                ty: ArgType::App("QuestionNumber"),
                optional: false,
            },
            Arg {
                name: "answer",
                ty: ArgType::Str(Input::Answer),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeAskAnswer"),
        confirm: true,
        about: "Answers an open question after the native confirm (registry op `ask.answer`, provenance app); it only records, and tells no session.",
    },
    CommandSpec {
        name: "act_allow_protected",
        args: &[
            PROJECT,
            SLICE,
            Arg {
                name: "sha",
                ty: ArgType::Str(Input::Sha),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Allows exactly the paths of a slice's open protected request after the native confirm, bound to the commit the card showed (registry op `allow-protected`); refused when the refusal has moved.",
    },
    CommandSpec {
        name: "act_baseline_accept",
        args: &[
            PROJECT,
            SLICE,
            Arg {
                name: "sha",
                ty: ArgType::Str(Input::Sha),
                optional: false,
            },
            ENGINE_STEP,
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Accepts the candidate goldens of a slice's rebaseline after the native confirm, bound to the refused commit and the proof step the card showed (registry op `baseline.accept`); refused when either has moved, or while a proof job runs.",
    },
    CommandSpec {
        name: "act_remeasure_accept",
        args: &[
            PROJECT,
            Arg {
                name: "sha",
                ty: ArgType::Str(Input::Sha),
                optional: false,
            },
            ENGINE_STEP,
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Accepts the environment's re-measure after the native confirm, bound to the re-measured head and the proof step the card showed (registry op `baseline.accept --env`); refused when either has moved, or while a proof job runs.",
    },
    CommandSpec {
        name: "queue_note",
        args: &[
            PROJECT,
            Arg {
                name: "text",
                ty: ArgType::Str(Input::Note),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeQueueNote"),
        confirm: true,
        about: "Adds a note to today's queue after the native confirm (registry op `queue.note`).",
    },
    CommandSpec {
        name: "adopt_view",
        args: &[],
        returns: Shape::App("AdoptView"),
        confirm: false,
        about: "The folder being adopted, its steps and its current plan.",
    },
    CommandSpec {
        name: "adopt_plan",
        args: &[ADOPT_STEP, ADOPT_LANG, GATE_COMMAND],
        returns: Shape::App("AdoptView"),
        confirm: false,
        about: "Reads the init, setup or commit plan without writing; init's with the owner's gate command (`verify`, init only).",
    },
    CommandSpec {
        name: "adopt_apply",
        args: &[ADOPT_STEP, ADOPT_LANG, GATE_COMMAND, REMOTE_ADDRESS],
        returns: Shape::App("AdoptView"),
        confirm: true,
        about: "Re-reads and compares the step's plan, then applies it after the owner check and a native confirm: Git, Adopt (with `verify`), Set up, Commit the adoption, or Private origin (`git remote add` of `origin`, then Attest…).",
    },
    CommandSpec {
        name: "adopt_undo",
        args: &[],
        returns: Shape::App("AdoptView"),
        confirm: true,
        about: "Rolls back only the init transaction this app applied, before setup.",
    },
    CommandSpec {
        name: "adopt_close",
        args: &[],
        returns: Shape::App("AdoptView"),
        confirm: false,
        about: "Forgets the picked folder without changing the disk.",
    },
    CommandSpec {
        name: "checks_run",
        args: &[PROJECT],
        returns: Shape::App("ChecksView"),
        confirm: false,
        about: "Runs caster doctor in the project's main root and returns redacted findings.",
    },
    CommandSpec {
        name: "checks_fix",
        args: &[PROJECT, CHECK],
        returns: Shape::App("ChecksView"),
        confirm: true,
        about: "Runs the closed-table fix for a check from the project's last run after a native confirm.",
    },
    CommandSpec {
        name: "app_mode",
        args: &[],
        returns: Shape::App("AppMode"),
        confirm: false,
        about: "What the window shows: the launcher, a setup flow or the open project.",
    },
    CommandSpec {
        name: "launcher_list",
        args: &[],
        returns: Shape::App("LauncherView"),
        confirm: false,
        about: "The launcher: every listed or recent project with its state, and what the launcher can do.",
    },
    CommandSpec {
        name: "launcher_open",
        args: &[ROW],
        returns: Shape::App("AppMode"),
        confirm: false,
        about: "Opens a ready row's project, or starts the setup flow of a row that needs setup.",
    },
    CommandSpec {
        name: "launcher_open_folder",
        args: &[],
        returns: Shape::App("AppMode"),
        confirm: true,
        about: "Picks a folder in a native dialog, then opens it or starts its setup flow.",
    },
    CommandSpec {
        name: "launcher_create",
        args: &[Arg {
            name: "name",
            ty: ArgType::Str(Input::ProjectName),
            optional: false,
        }],
        returns: Shape::App("AppMode"),
        confirm: true,
        about: "Picks a location, creates the named folder and runs git init after a native confirm, then starts its setup flow.",
    },
    CommandSpec {
        name: "launcher_reveal",
        args: &[ROW],
        returns: Shape::Nothing,
        confirm: false,
        about: "Shows a row's folder in Explorer.",
    },
    CommandSpec {
        name: "launcher_remove",
        args: &[ROW],
        returns: Shape::App("LauncherView"),
        confirm: true,
        about: "Runs `caster uninstall --scope machine` after a native confirm; the project's files stay.",
    },
    CommandSpec {
        name: "launcher_delete",
        args: &[ROW],
        returns: Shape::App("LauncherView"),
        confirm: true,
        about: "Removes the project from the list, then moves its folder to the Recycle Bin after one native confirm.",
    },
    CommandSpec {
        name: "project_close",
        args: &[],
        returns: Shape::App("AppMode"),
        confirm: false,
        about: "Closes the open project and shows the launcher; nothing on disk changes.",
    },
    CommandSpec {
        name: "setup_checks",
        args: &[],
        returns: Shape::App("AdoptView"),
        confirm: false,
        about: "Runs caster doctor in the setup flow's folder, after setup only.",
    },
    CommandSpec {
        name: "setup_fix",
        args: &[CHECK],
        returns: Shape::App("AdoptView"),
        confirm: true,
        about: "Runs the closed-table fix for a failing check of the setup flow's folder after a native confirm.",
    },
    CommandSpec {
        name: "setup_open",
        args: &[],
        returns: Shape::App("AppMode"),
        confirm: false,
        about: "Opens the set-up project once the adoption's commit is done or had nothing to commit.",
    },
    CommandSpec {
        name: "diagnostics_get",
        args: &[],
        returns: Shape::App("Diagnostics"),
        confirm: false,
        about: "The redacted versions, paths, owner facts, recent IPC trace and app log.",
    },
    CommandSpec {
        name: "diagnostics_copy",
        args: &[],
        returns: Shape::Nothing,
        confirm: false,
        about: "Copies the diagnostics report as redacted plain text through send.rs.",
    },
    CommandSpec {
        name: "devtools_open",
        args: &[],
        returns: Shape::Nothing,
        confirm: false,
        about: "Opens the main window's DevTools when the DevTools setting is on.",
    },
    CommandSpec {
        name: "engine_status",
        args: &[PROJECT],
        returns: Shape::Contract("caster.engine.status/1"),
        confirm: false,
        about: "The engine's state, the steps waiting on the owner and the newest steps (registry op `engine.status`).",
    },
    CommandSpec {
        name: "step_feed",
        args: &[
            PROJECT,
            ENGINE_STEP,
            Arg {
                name: "before",
                ty: ArgType::App("FeedSequence"),
                optional: true,
            },
        ],
        returns: Shape::Contract("caster.session.feed/1"),
        confirm: false,
        about: "A listed engine step's stream as a feed: the latest page, or the older page before an item's sequence number.",
    },
    CommandSpec {
        name: "act_engine_start",
        args: &[PROJECT],
        returns: Shape::App("ActOutcomeEngineStart"),
        confirm: true,
        about: "Starts the project's engine, or resumes an interrupted one, after the owner check and the native confirm (registry op `engine.start`).",
    },
    CommandSpec {
        name: "act_engine_stop",
        args: &[PROJECT],
        returns: Shape::App("ActOutcomeEngineStop"),
        confirm: true,
        about: "Stops the project's engine after the owner check and the native confirm; its running agent steps stay resumable (registry op `engine.stop`).",
    },
    CommandSpec {
        name: "act_release",
        args: &[PROJECT],
        returns: Shape::App("ActOutcomeAskRelease"),
        confirm: true,
        about: "Send answers: the steps waiting on the owner resume now, after the owner check and the native confirm (registry op `ask.release`, provenance app).",
    },
    CommandSpec {
        name: "act_request",
        args: &[
            PROJECT,
            Arg {
                name: "to",
                ty: ArgType::Str(Input::Specialist),
                optional: false,
            },
            Arg {
                name: "text",
                ty: ArgType::Str(Input::Request),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Asks a specialist by name (or the Head) after the native confirm; the op resolves the name and numbers the request (registry op `request`, provenance app).",
    },
    CommandSpec {
        name: "act_cancel",
        args: &[
            PROJECT,
            Arg {
                name: "request",
                ty: ArgType::Str(Input::RequestId),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Cancels a request, open or with its quote held, after the native confirm (registry op `cancel`, provenance app).",
    },
    CommandSpec {
        name: "act_go_request",
        args: &[
            PROJECT,
            Arg {
                name: "request",
                ty: ArgType::Str(Input::RequestId),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Lets a request's held quote into the plan after the native confirm (registry op `go` with the request, provenance app).",
    },
    CommandSpec {
        name: "act_machine",
        args: &[
            PROJECT,
            Arg {
                name: "jobs",
                ty: ArgType::Str(Input::MachineJobs),
                optional: false,
            },
        ],
        returns: Shape::App("ActOutcomeOwnerAct"),
        confirm: true,
        about: "Release the machine: the proof jobs the card showed run now instead of in the night window, after the native confirm (registry op `machine`, provenance app); refused when a job waits that the card or the dialog did not show.",
    },
    CommandSpec {
        name: "frontend_error",
        args: &[
            Arg {
                name: "screen",
                ty: ArgType::Str(Input::Screen),
                optional: false,
            },
            Arg {
                name: "name",
                ty: ArgType::Str(Input::CrashName),
                optional: false,
            },
            Arg {
                name: "message",
                ty: ArgType::Str(Input::CrashMessage),
                optional: false,
            },
            Arg {
                name: "stack",
                ty: ArgType::Str(Input::CrashStack),
                optional: false,
            },
            Arg {
                name: "components",
                ty: ArgType::Str(Input::CrashStack),
                optional: false,
            },
        ],
        returns: Shape::Nothing,
        confirm: false,
        about: "A screen's crash, caught by its error boundary: capped, redacted and written to app.log.",
    },
    CommandSpec {
        name: "proof_show",
        args: &[PROJECT, SLICE],
        returns: Shape::Contract("caster.proof.show/1"),
        confirm: false,
        about: "A slice's proof receipts, or with `remeasure` the engine's re-measures of the proof environment, newest first, with each run's evidence files and each receipt's goldens (registry op `proof.show`).",
    },
    CommandSpec {
        name: "evidence_file",
        args: &[
            PROJECT,
            SLICE,
            Arg {
                name: "receipt",
                ty: ArgType::App("EvidenceEntry"),
                optional: false,
            },
            Arg {
                name: "subject",
                ty: ArgType::Str(Input::Subject),
                optional: false,
            },
            Arg {
                name: "run",
                ty: ArgType::Str(Input::EvidenceRun),
                optional: false,
            },
            Arg {
                name: "entry",
                ty: ArgType::App("EvidenceEntry"),
                optional: false,
            },
        ],
        returns: Shape::Contract("caster.evidence.file/1"),
        confirm: false,
        about: "One evidence file or golden of a receipt, by the receipt's and the file's positions in `proof_show`'s lists; Rust takes the name from `proof show` and reads it through the manifest (registry op `evidence.file`).",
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
        name: "owner:changed",
        payload: Shape::App("OwnerCheck"),
        about: "The owner check changed: the CLI's version, read again before an act, no longer matches (or matches again).",
    },
    EventSpec {
        name: "mode:changed",
        payload: Shape::App("AppMode"),
        about: "The window switched between the launcher, a setup flow and the open project.",
    },
    EventSpec {
        name: "app:open-needs",
        payload: Shape::Nothing,
        about: "A toast click asks the existing window to show Needs you.",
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

/// The name the review's verdict takes in the generated TypeScript.
pub const REVIEW_VERDICT: &str = "ReviewVerdict";

/// CR: caster-contracts::review::Verdict. Two contract types are named `Verdict` (the budget's and the review's), and
/// `cargo xtask app gen` refuses two different definitions under one name, so `slice_show` and `review_show` cannot
/// name their contracts yet. Until the review's verdict carries a schema name of its own, the manifest gives these
/// two commands their contract's schema as an app type, with the review's `Verdict` definition renamed
/// [`REVIEW_VERDICT`]. The JSON on the wire is the contract's, unchanged (`app_reads_match_cli_data`).
fn review_named(mut schema: Value) -> Value {
    let from = "#/$defs/Verdict";
    let to = format!("#/$defs/{REVIEW_VERDICT}");
    fn walk(v: &mut Value, from: &str, to: &str) {
        match v {
            Value::Object(m) => {
                if m.get("$ref").and_then(Value::as_str) == Some(from) {
                    m.insert("$ref".into(), Value::String(to.to_string()));
                }
                for x in m.values_mut() {
                    walk(x, from, to);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, from, to)),
            _ => {}
        }
    }
    if let Some(defs) = schema.get_mut("$defs").and_then(Value::as_object_mut)
        && let Some(v) = defs.remove("Verdict")
    {
        defs.insert(REVIEW_VERDICT.into(), v);
    }
    walk(&mut schema, from, &to);
    schema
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
        ("FeedSequence", feed_sequence()),
        ("Notice", output::<Notice>()),
        ("SmokePage", input::<SmokePage>()),
        ("HistorySpan", input::<HistorySpan>()),
        ("SliceDetail", review_named(output::<SliceDetail>())),
        ("ReviewShow", review_named(output::<ReviewShow>())),
        ("OwnerCheck", output::<OwnerCheck>()),
        ("QuestionNumber", question_number()),
        ("ActOutcomeOwnerAct", output::<ActOutcome<OwnerActOutput>>()),
        ("ActOutcomeAskAnswer", output::<ActOutcome<AskAnswer>>()),
        ("ActOutcomeQueueNote", output::<ActOutcome<QueueNote>>()),
        ("AdoptView", output::<crate::ipc::types::AdoptView>()),
        ("ChecksView", output::<crate::ipc::types::ChecksView>()),
        ("AppMode", output::<crate::ipc::types::AppMode>()),
        ("LauncherView", output::<crate::ipc::types::LauncherView>()),
        ("AdoptStepKind", input::<crate::ipc::types::AdoptStepKind>()),
        ("OwnerLanguage", input::<crate::ipc::types::OwnerLanguage>()),
        ("Diagnostics", output::<Diagnostics>()),
        ("ActOutcomeEngineStart", output::<ActOutcome<EngineStartOutput>>()),
        ("ActOutcomeEngineStop", output::<ActOutcome<EngineStopOutput>>()),
        ("ActOutcomeAskRelease", output::<ActOutcome<AskRelease>>()),
        ("EvidenceEntry", evidence_entry()),
    ]
}

/// The schema of `act_answer`'s `n`: a question number, a positive integer (the argument is never free text).
fn question_number() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "QuestionNumber",
        "description": "A question's number, `Q<n>`.",
        "type": "integer",
        "format": "uint32",
        "minimum": 1
    })
}

/// The schema of `evidence_file`'s `entry`: a position in one of `proof_show`'s lists (a run's files or a receipt's
/// goldens), never a name.
fn evidence_entry() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "EvidenceEntry",
        "description": "A position, from 0, in `proof_show`'s receipts, or in a run's files or a receipt's goldens as it lists them.",
        "type": "integer",
        "format": "uint32",
        "minimum": 0
    })
}

/// The schema of `step_feed`'s optional `before`: a feed item's positive sequence number.
fn feed_sequence() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "FeedSequence",
        "description": "A feed item's positive sequence number.",
        "type": "integer",
        "format": "uint64",
        "minimum": 1
    })
}

fn shape(s: Shape) -> Value {
    match s {
        Shape::Contract(c) => json!({ "contract": c }),
        Shape::App(a) => json!({ "app": a }),
        Shape::Nothing => json!({ "nothing": true }),
    }
}

/// The schema of one argument: a string with its `x-input` kind (and its cap, for a free text), or a reference to
/// an app type.
fn arg_schema(ty: ArgType) -> Value {
    match ty {
        ArgType::Str(kind) => match kind.max_chars() {
            Some(max) => json!({ "type": "string", "x-input": kind.as_str(), "maxLength": max }),
            None => json!({ "type": "string", "x-input": kind.as_str() }),
        },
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
