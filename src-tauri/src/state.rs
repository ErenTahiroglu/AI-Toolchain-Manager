use crate::{
    error::{AppError, AppResult},
    health::{HealthReport, PreviousShutdown, TrayState},
};
use rusqlite::Connection;
use std::sync::{
    atomic::{AtomicBool, AtomicU32},
    Arc, Mutex,
};

pub struct AppState {
    /// `None` means the database could not be opened: the app runs degraded and refuses mutations.
    pub db: Mutex<Option<Connection>>,
    pub startup_error: Option<AppError>,
    pub data_dir: String,
    pub tray: Mutex<TrayState>,
    pub previous_shutdown: PreviousShutdown,
    pub last_report: Mutex<Option<HealthReport>>,
    /// Caps UI error reports per session so a render loop cannot flood the log.
    pub ui_error_count: AtomicU32,
    /// P2B: at most one live GitHub CI assessment at a time (released when the blocking work ends, not when a caller stops waiting).
    pub ci_assess_in_flight: Arc<AtomicBool>,
    /// S2-C1b: the last completed assessment (memory only) and the explicit export of it.
    pub ci_export: crate::mcp_export::ExportService,
    /// The installation workflow (catalog -> preview -> confirm -> result). Its supply is empty in a release build.
    pub install: crate::install_flow::InstallService,
}

impl AppState {
    pub fn with_db<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let guard =
            self.db.lock().map_err(|_| AppError::new("STATE_POISONED", "Uygulama içi durum bozuldu; uygulamayı yeniden başlatın."))?;
        match guard.as_ref() {
            Some(conn) => f(conn),
            None => Err(AppError::db_unavailable()),
        }
    }

    pub fn tray_state(&self) -> TrayState {
        self.tray.lock().map(|t| *t).unwrap_or(TrayState::Failed)
    }
}
