use serde::{Deserialize, Serialize};
use specta::Type;
use thiserror::Error;

/// Structured, user-facing error payload serialized across Tauri IPC.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UiErrorPayload {
    pub code: String,
    pub title: String,
    pub message: String,
    pub suggestion: Option<String>,
    pub technical_detail: Option<String>,
    pub recoverable: bool,
}

/// Unified domain error enum shared across all `core-*` crates.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error during {context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Database error: {0}")]
    Database(String),

    #[error("Instance '{instance_id}' is busy: {reason}")]
    InstanceBusy { instance_id: String, reason: String },

    #[error("Unsafe runtime environment: {reason}")]
    UnsafeEnvironment { code: String, reason: String },

    #[error("Invalid path '{path}': {reason}")]
    InvalidPath { path: String, reason: String },

    #[error("Task '{task_id}' not found")]
    TaskNotFound { task_id: String },

    #[error("Operation canceled")]
    Canceled,

    #[error("Another MorphCraft instance is already using data directory '{data_dir}'")]
    AlreadyRunning { data_dir: String },

    #[error("{0}")]
    Validation(String),

    #[error("{reason}")]
    IncompatibleComponents {
        reason: String,
        suggestion: Option<String>,
    },

    #[error("{context}: {detail}")]
    Network { context: String, detail: String },

    #[error("{0}")]
    Auth(String),

    #[error("{0}")]
    Internal(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub fn to_ui_payload(&self) -> UiErrorPayload {
        match self {
            Self::Io { context, source } => UiErrorPayload {
                code: "E_IO".to_string(),
                title: "文件读写失败".to_string(),
                message: format!("在执行“{context}”时无法访问磁盘文件。"),
                suggestion: Some(
                    "请检查磁盘剩余空间、文件权限，或确认杀毒软件未锁定目标文件。".to_string(),
                ),
                technical_detail: Some(source.to_string()),
                recoverable: true,
            },
            Self::Serde(err) => UiErrorPayload {
                code: "E_SERDE".to_string(),
                title: "配置数据解析失败".to_string(),
                message: "本地 JSON 配置文件格式异常。".to_string(),
                suggestion: Some("可尝试备份并重置受损的配置文件后重试。".to_string()),
                technical_detail: Some(err.to_string()),
                recoverable: true,
            },
            Self::Database(detail) => UiErrorPayload {
                code: "E_DATABASE".to_string(),
                title: "本地数据异常".to_string(),
                message: "本地数据文件读写失败。".to_string(),
                suggestion: Some("请确认没有其他程序占用数据目录后重试。".to_string()),
                technical_detail: Some(detail.clone()),
                recoverable: true,
            },
            Self::InstanceBusy {
                instance_id,
                reason,
            } => UiErrorPayload {
                code: "E_INSTANCE_BUSY".to_string(),
                title: "版本正在忙碌中".to_string(),
                message: format!("版本 ({instance_id}) 当前正被占用：{reason}。"),
                suggestion: Some("请等待当前操作或游戏结束后再试。".to_string()),
                technical_detail: None,
                recoverable: true,
            },
            Self::UnsafeEnvironment { code, reason } => UiErrorPayload {
                code: code.clone(),
                title: "运行目录存在风险".to_string(),
                message: reason.clone(),
                suggestion: Some("请将启动器移动到不含感叹号 `!` 的本地普通文件夹中。".to_string()),
                technical_detail: None,
                recoverable: false,
            },
            Self::InvalidPath { path, reason } => UiErrorPayload {
                code: "E_INVALID_PATH".to_string(),
                title: "路径不合法".to_string(),
                message: format!("路径 “{path}” 无法使用：{reason}。"),
                suggestion: Some("请更换为常规本地磁盘路径。".to_string()),
                technical_detail: None,
                recoverable: true,
            },
            Self::TaskNotFound { task_id } => UiErrorPayload {
                code: "E_TASK_NOT_FOUND".to_string(),
                title: "任务不存在".to_string(),
                message: format!("找不到指定的后台任务（{task_id}），可能已完成或被清理。"),
                suggestion: None,
                technical_detail: None,
                recoverable: true,
            },
            Self::Canceled => UiErrorPayload {
                code: "E_CANCELED".to_string(),
                title: "任务已取消".to_string(),
                message: "操作已被用户取消，临时数据已清理。".to_string(),
                suggestion: None,
                technical_detail: None,
                recoverable: true,
            },
            Self::AlreadyRunning { data_dir } => UiErrorPayload {
                code: "E_ALREADY_RUNNING".to_string(),
                title: "启动器已在运行".to_string(),
                message: format!("已有 MorphCraft 进程正在使用数据目录：{data_dir}。"),
                suggestion: Some("已自动唤醒现有主窗口。".to_string()),
                technical_detail: None,
                recoverable: true,
            },
            Self::Validation(reason) => UiErrorPayload {
                code: "E_VALIDATION".to_string(),
                title: "操作提示".to_string(),
                message: reason.clone(),
                suggestion: None,
                technical_detail: None,
                recoverable: true,
            },
            Self::IncompatibleComponents { reason, suggestion } => UiErrorPayload {
                code: "E_INCOMPATIBLE".to_string(),
                title: "组件兼容性提示".to_string(),
                message: reason.clone(),
                suggestion: suggestion.clone(),
                technical_detail: None,
                recoverable: true,
            },
            Self::Network { context, detail } => UiErrorPayload {
                code: "E_NETWORK".to_string(),
                title: "网络连接失败".to_string(),
                message: format!("{context}失败，请检查网络连接后重试。"),
                suggestion: Some("若开启了代理或加速器，请检查代理配置后重试。".to_string()),
                technical_detail: Some(detail.clone()),
                recoverable: true,
            },
            Self::Auth(reason) => UiErrorPayload {
                code: "E_AUTH".to_string(),
                title: "账号认证提示".to_string(),
                message: reason.clone(),
                suggestion: None,
                technical_detail: None,
                recoverable: true,
            },
            Self::Internal(detail) => UiErrorPayload {
                code: "E_INTERNAL".to_string(),
                title: "内部运行错误".to_string(),
                message: "发生了未预期的内部状态错误。".to_string(),
                suggestion: Some("请查看或导出 logs/ 目录下的运行日志以定位问题。".to_string()),
                technical_detail: Some(detail.clone()),
                recoverable: true,
            },
        }
    }
}

impl From<AppError> for UiErrorPayload {
    fn from(value: AppError) -> Self {
        value.to_ui_payload()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_semantic_errors_to_friendly_ui_payloads() {
        let v = AppError::Validation("离线角色名不能为空".to_string()).to_ui_payload();
        assert_eq!(v.code, "E_VALIDATION");
        assert_eq!(v.title, "操作提示");
        assert_eq!(v.message, "离线角色名不能为空");
        assert!(v.technical_detail.is_none());

        let inc = AppError::IncompatibleComponents {
            reason: "Forge 47.4 与 OptiFine 不兼容".to_string(),
            suggestion: Some("请改用 Forge 47.2.x 或 Embeddium + Oculus".to_string()),
        }
        .to_ui_payload();
        assert_eq!(inc.code, "E_INCOMPATIBLE");
        assert_eq!(inc.title, "组件兼容性提示");
        assert!(inc.suggestion.as_deref().unwrap_or("").contains("47.2.x"));

        let net = AppError::Network {
            context: "连接微软认证服务".to_string(),
            detail: "timed out".to_string(),
        }
        .to_ui_payload();
        assert_eq!(net.code, "E_NETWORK");
        assert_eq!(net.technical_detail.as_deref(), Some("timed out"));

        let auth = AppError::Auth("该微软账号尚未购买 Minecraft".to_string()).to_ui_payload();
        assert_eq!(auth.code, "E_AUTH");
        assert_eq!(auth.title, "账号认证提示");
    }
}
