use std::fs;
use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder as RollingBuilder, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Initializes daily rolling file logs under `<data_dir>/logs/morphcraft.log.YYYY-MM-DD`
/// alongside stderr output, plus a panic hook so fatal crashes are persisted to disk.
pub fn init_logging(logs_dir: &Path) -> WorkerGuard {
    let _ = fs::create_dir_all(logs_dir);
    let (non_blocking, guard) = match RollingBuilder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("morphcraft.log")
        .build(logs_dir)
    {
        Ok(file_appender) => tracing_appender::non_blocking(file_appender),
        Err(_) => tracing_appender::non_blocking(std::io::sink()),
    };

    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tauri=info"));

    let _ = tracing_subscriber::registry()
        .with(env_filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_target(true)
                .with_writer(non_blocking),
        )
        .with(tracing_subscriber::fmt::layer().with_target(true))
        .try_init();

    std::panic::set_hook(Box::new(|panic_info| {
        tracing::error!(panic = %panic_info, "Unhandled fatal panic captured");
    }));

    guard
}
