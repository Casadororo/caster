//! The error contract: one `ErrorCode` enum, its category, exit code and retry hint (architecture §6.2).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The category of an error code (architecture §6.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Category {
    Usage,
    Config,
    Policy,
    Owner,
    Git,
    Gate,
    Review,
    Flow,
    Provider,
    Io,
    #[default]
    Internal,
}

/// Every error caster reports. Serialised as `SCREAMING_SNAKE_CASE` (`GATE_FAILED`).
///
/// `Debug` prints the serialised name too, so `CasterError`'s message reads `GATE_FAILED: ...`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ErrorCode {
    // usage
    Usage,
    ContractUnsupported,
    // config
    ConfigMissing,
    ConfigInvalid,
    ConfigScope,
    ConfigSchemaNewer,
    // policy
    PolicyDenied,
    CapabilityDenied,
    SecretDetected,
    // owner
    OwnerOnly,
    OwnerAnswerRequired,
    ProtectedPathTouched,
    CharterScope,
    ForeignHandoff,
    ExamInvalid,
    Ratchet,
    RebaselinePending,
    // git
    GitFailed,
    DirtyTree,
    MergeConflict,
    NotFastForward,
    PushRemote,
    NotPrivate,
    // gate
    GateFailed,
    GateMissing,
    GateRunning,
    RegenDirty,
    ProofMissing,
    ProofStale,
    // review
    ReviewMissing,
    ReviewUndecided,
    ReviewInvalid,
    ReviewStale,
    // flow
    NotFound,
    BriefLint,
    BriefUncommitted,
    AcceptanceFailed,
    HoldActive,
    BudgetHold,
    RunActive,
    ReportInvalid,
    EvidenceTooLarge,
    // provider
    ProviderUnavailable,
    ProviderAuth,
    ExecutorFailed,
    // io
    Io,
    TxnFailed,
    TxnConflict,
    LockTimeout,
    // internal
    #[default]
    Internal,
    VersionSkew,
}

impl ErrorCode {
    /// Every code, in the order of the table in architecture §6.2.
    pub const ALL: &'static [ErrorCode] = &[
        Self::Usage,
        Self::ContractUnsupported,
        Self::ConfigMissing,
        Self::ConfigInvalid,
        Self::ConfigScope,
        Self::ConfigSchemaNewer,
        Self::PolicyDenied,
        Self::CapabilityDenied,
        Self::SecretDetected,
        Self::OwnerOnly,
        Self::OwnerAnswerRequired,
        Self::ProtectedPathTouched,
        Self::CharterScope,
        Self::ForeignHandoff,
        Self::ExamInvalid,
        Self::Ratchet,
        Self::RebaselinePending,
        Self::GitFailed,
        Self::DirtyTree,
        Self::MergeConflict,
        Self::NotFastForward,
        Self::PushRemote,
        Self::NotPrivate,
        Self::GateFailed,
        Self::GateMissing,
        Self::GateRunning,
        Self::RegenDirty,
        Self::ProofMissing,
        Self::ProofStale,
        Self::ReviewMissing,
        Self::ReviewUndecided,
        Self::ReviewInvalid,
        Self::ReviewStale,
        Self::NotFound,
        Self::BriefLint,
        Self::BriefUncommitted,
        Self::AcceptanceFailed,
        Self::HoldActive,
        Self::BudgetHold,
        Self::RunActive,
        Self::ReportInvalid,
        Self::EvidenceTooLarge,
        Self::ProviderUnavailable,
        Self::ProviderAuth,
        Self::ExecutorFailed,
        Self::Io,
        Self::TxnFailed,
        Self::TxnConflict,
        Self::LockTimeout,
        Self::Internal,
        Self::VersionSkew,
    ];

    /// The serialised name, for example `GATE_FAILED`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "USAGE",
            Self::ContractUnsupported => "CONTRACT_UNSUPPORTED",
            Self::ConfigMissing => "CONFIG_MISSING",
            Self::ConfigInvalid => "CONFIG_INVALID",
            Self::ConfigScope => "CONFIG_SCOPE",
            Self::ConfigSchemaNewer => "CONFIG_SCHEMA_NEWER",
            Self::PolicyDenied => "POLICY_DENIED",
            Self::CapabilityDenied => "CAPABILITY_DENIED",
            Self::SecretDetected => "SECRET_DETECTED",
            Self::OwnerOnly => "OWNER_ONLY",
            Self::OwnerAnswerRequired => "OWNER_ANSWER_REQUIRED",
            Self::ProtectedPathTouched => "PROTECTED_PATH_TOUCHED",
            Self::CharterScope => "CHARTER_SCOPE",
            Self::ForeignHandoff => "FOREIGN_HANDOFF",
            Self::ExamInvalid => "EXAM_INVALID",
            Self::Ratchet => "RATCHET",
            Self::RebaselinePending => "REBASELINE_PENDING",
            Self::GitFailed => "GIT_FAILED",
            Self::DirtyTree => "DIRTY_TREE",
            Self::MergeConflict => "MERGE_CONFLICT",
            Self::NotFastForward => "NOT_FAST_FORWARD",
            Self::PushRemote => "PUSH_REMOTE",
            Self::NotPrivate => "NOT_PRIVATE",
            Self::GateFailed => "GATE_FAILED",
            Self::GateMissing => "GATE_MISSING",
            Self::GateRunning => "GATE_RUNNING",
            Self::RegenDirty => "REGEN_DIRTY",
            Self::ProofMissing => "PROOF_MISSING",
            Self::ProofStale => "PROOF_STALE",
            Self::ReviewMissing => "REVIEW_MISSING",
            Self::ReviewUndecided => "REVIEW_UNDECIDED",
            Self::ReviewInvalid => "REVIEW_INVALID",
            Self::ReviewStale => "REVIEW_STALE",
            Self::NotFound => "NOT_FOUND",
            Self::BriefLint => "BRIEF_LINT",
            Self::BriefUncommitted => "BRIEF_UNCOMMITTED",
            Self::AcceptanceFailed => "ACCEPTANCE_FAILED",
            Self::HoldActive => "HOLD_ACTIVE",
            Self::BudgetHold => "BUDGET_HOLD",
            Self::RunActive => "RUN_ACTIVE",
            Self::ReportInvalid => "REPORT_INVALID",
            Self::EvidenceTooLarge => "EVIDENCE_TOO_LARGE",
            Self::ProviderUnavailable => "PROVIDER_UNAVAILABLE",
            Self::ProviderAuth => "PROVIDER_AUTH",
            Self::ExecutorFailed => "EXECUTOR_FAILED",
            Self::Io => "IO",
            Self::TxnFailed => "TXN_FAILED",
            Self::TxnConflict => "TXN_CONFLICT",
            Self::LockTimeout => "LOCK_TIMEOUT",
            Self::Internal => "INTERNAL",
            Self::VersionSkew => "VERSION_SKEW",
        }
    }

    /// Looks a code up by its serialised name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == name)
    }

    /// The category of the code (architecture §6.2).
    pub fn category(self) -> Category {
        use ErrorCode::*;
        match self {
            Usage | ContractUnsupported => Category::Usage,
            ConfigMissing | ConfigInvalid | ConfigScope | ConfigSchemaNewer => Category::Config,
            PolicyDenied | CapabilityDenied | SecretDetected => Category::Policy,
            OwnerOnly | OwnerAnswerRequired | ProtectedPathTouched | CharterScope | ForeignHandoff | ExamInvalid
            | Ratchet | RebaselinePending => Category::Owner,
            GitFailed | DirtyTree | MergeConflict | NotFastForward | PushRemote | NotPrivate => Category::Git,
            GateFailed | GateMissing | GateRunning | RegenDirty | ProofMissing | ProofStale => Category::Gate,
            ReviewMissing | ReviewUndecided | ReviewInvalid | ReviewStale => Category::Review,
            NotFound | BriefLint | BriefUncommitted | AcceptanceFailed | HoldActive | BudgetHold | RunActive
            | ReportInvalid | EvidenceTooLarge => Category::Flow,
            ProviderUnavailable | ProviderAuth | ExecutorFailed => Category::Provider,
            Io | TxnFailed | TxnConflict | LockTimeout => Category::Io,
            Internal | VersionSkew => Category::Internal,
        }
    }

    /// The process exit code (architecture §6.2): 1 internal, 2 usage, 3 refused by policy or capability,
    /// 4 not found, 5 precondition not met, 6 owner action required, 7 provider unavailable, 10 findings.
    pub fn exit_code(self) -> u8 {
        use ErrorCode::*;
        match self {
            Usage | ContractUnsupported => 2,
            PolicyDenied | CapabilityDenied | SecretDetected | PushRemote | NotPrivate => 3,
            NotFound | ConfigMissing => 4,
            ConfigSchemaNewer | DirtyTree | MergeConflict | NotFastForward | GateFailed | GateMissing | GateRunning
            | RegenDirty | ProofMissing | ProofStale | ReviewMissing | ReviewUndecided | ReviewStale
            | BriefUncommitted | AcceptanceFailed | HoldActive | BudgetHold | RunActive | EvidenceTooLarge
            | TxnConflict | LockTimeout | VersionSkew => 5,
            OwnerOnly | OwnerAnswerRequired | ProtectedPathTouched | CharterScope | ForeignHandoff | ExamInvalid
            | Ratchet | RebaselinePending => 6,
            ProviderUnavailable | ProviderAuth | ExecutorFailed => 7,
            ConfigInvalid | ConfigScope | ReviewInvalid | BriefLint | ReportInvalid => 10,
            GitFailed | Io | TxnFailed | Internal => 1,
        }
    }

    /// Whether retrying the same call later may succeed without any other change.
    pub fn retryable(self) -> bool {
        matches!(self, Self::ProviderUnavailable | Self::LockTimeout | Self::GateRunning)
    }
}

impl fmt::Debug for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a human or agent should do about an error, for example `{action: "run", command: "caster gate run"}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Remediation {
    /// `run`, `ask_owner`, `edit` or `docs`.
    pub action: String,
    pub command: Option<String>,
}

impl Remediation {
    /// A remediation that runs one command.
    pub fn run(command: impl Into<String>) -> Self {
        Self {
            action: "run".into(),
            command: Some(command.into()),
        }
    }
}

/// A machine-actionable way to recover from an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Recovery {
    RetryAfter { seconds: u64 },
    Run { command: String },
    AskOwner { question: String },
    Resume { agent_id: String },
}

/// The error every op returns. Messages are fixed strings plus non-secret values (architecture §6.2).
#[derive(Debug, Clone, Default, PartialEq, thiserror::Error, Serialize, Deserialize, JsonSchema)]
#[error("{code:?}: {message}")]
#[serde(default)]
#[non_exhaustive]
pub struct CasterError {
    pub code: ErrorCode,
    pub category: Category,
    pub message: String,
    pub retryable: bool,
    pub remediation: Option<Remediation>,
    pub recovery: Option<Recovery>,
}

impl CasterError {
    /// An error with the category and retry hint of its code.
    pub fn new(code: ErrorCode, msg: impl Into<String>) -> Self {
        Self {
            code,
            category: code.category(),
            message: msg.into(),
            retryable: code.retryable(),
            remediation: None,
            recovery: None,
        }
    }

    /// Adds the remediation "run this command".
    pub fn with_run(mut self, cmd: &str) -> Self {
        self.remediation = Some(Remediation::run(cmd));
        self
    }

    /// Adds a machine-actionable recovery.
    pub fn with_recovery(mut self, recovery: Recovery) -> Self {
        self.recovery = Some(recovery);
        self
    }

    /// The process exit code of this error's code.
    pub fn exit_code(&self) -> u8 {
        self.code.exit_code()
    }
}
