pub mod bootstrap;
pub mod env_guard;
pub mod error;
pub mod mutex;
pub mod safe_num;
pub mod secrets;
pub mod task;

pub use bootstrap::{
    APP_NAME, BUNDLE_IDENTIFIER, BootstrapConfig, LaunchStorageMode, NetworkProxyConfig, ProxyMode,
    ResolvedAppPaths, UiPerformanceConfig, atomic_write_json,
};
pub use env_guard::{
    EnvironmentSafetyGuard, EnvironmentSafetyIssue, EnvironmentSafetyReport, SafetyIssueCode,
    SafetySeverity,
};
pub use error::{AppError, AppResult, UiErrorPayload};
pub use mutex::{InstanceLockGuard, InstanceLockManager};
pub use safe_num::{JS_MAX_SAFE_INTEGER, SafeJsUint};
pub use secrets::{AppSecrets, CredentialSource, CredentialStatusSummary};
pub use task::{
    STREAM_ACCUMULATOR_FLUSH_BYTES, StreamByteAccumulator, SubtaskSnapshot, TaskBusFrame, TaskKind,
    TaskNode, TaskRegistry, TaskSnapshot, TaskStatus, unix_timestamp_ms,
};
