//! Сервер в программе: запуск и остановка по настройкам (settings.json, раздел server), состояние
//! и адреса для окна настроек. Сервер запускается, когда интерфейс готов и передал строки для
//! телефона (команда start_server после показа окна): запуск программы он не задерживает.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use super::{Config, Host, Labels, Server};
use crate::config::ServerSettings;
use crate::error::{Error, Result};
use crate::library::Library;
use crate::network::{self, Address};
use crate::state::{AppState, EVENT_LIBRARY_CHANGED};

const MAIN_WINDOW: &str = "main";
/// Самый длинный пароль.
const MAX_PASSWORD: usize = 200;

struct AppHost(AppHandle);

impl Host for AppHost {
    fn library(&self) -> Result<Arc<Library>> {
        self.0.state::<AppState>().library()
    }

    fn reading_changed(&self, book_id: i64, status_changed: bool) {
        if status_changed {
            let _ = self.0.emit_to(MAIN_WINDOW, EVENT_LIBRARY_CHANGED, ());
        }
        let _ = self
            .0
            .emit_to(MAIN_WINDOW, crate::reader::EVENT_READING_CHANGED, book_id);
    }
}

#[derive(Default)]
pub struct Service {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    server: Option<Server>,
    /// Строки для телефона: пока их нет (интерфейс не готов), сервер не запускается.
    labels: Option<Arc<Labels>>,
    /// Ошибка последнего запуска: код (ключ в t.errors) и подробности.
    error: Option<(&'static str, String)>,
}

impl Service {
    /// Приводит сервер в соответствие с настройками: запускает, останавливает, меняет порт или
    /// пароль (пароль и строки — без перезапуска).
    fn apply(&self, app: &AppHandle, settings: &ServerSettings, labels: Option<Labels>) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(labels) = labels {
            inner.labels = Some(Arc::new(labels));
        }
        let Some(labels) = inner.labels.clone() else {
            return;
        };
        if !settings.enabled {
            if let Some(server) = inner.server.take() {
                server.stop();
            }
            inner.error = None;
            return;
        }
        let config = Config {
            password: (settings.auth && !settings.password.is_empty())
                .then(|| settings.password.clone()),
            labels,
        };
        if let Some(server) = &inner.server
            && server.local_addr().port() == settings.port
        {
            server.configure(config);
            inner.error = None;
            return;
        }
        if let Some(server) = inner.server.take() {
            server.stop();
        }
        let addr = SocketAddr::from((bind_host(), settings.port));
        match Server::start(addr, config, Arc::new(AppHost(app.clone()))) {
            Ok(server) => {
                inner.server = Some(server);
                inner.error = None;
            }
            Err(e) => {
                let error = match e.kind() {
                    // Порт занят другой программой или зарезервирован Windows (Hyper-V).
                    ErrorKind::AddrInUse | ErrorKind::PermissionDenied => {
                        Error::PortBusy(settings.port)
                    }
                    _ => Error::Io(e),
                };
                inner.error = Some((error.code(), error.to_string()));
            }
        }
    }

    fn status(&self, settings: ServerSettings) -> ServerStatus {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        ServerStatus {
            settings,
            running: inner.server.is_some(),
            error: inner
                .error
                .clone()
                .map(|(code, detail)| ErrorInfo { code, detail }),
        }
    }
}

/// Сервер слушает все сети компьютера. `BURMA_SERVER_HOST=127.0.0.1` — только этот компьютер:
/// для проверок интерфейса, без окна брандмауэра Windows.
fn bind_host() -> IpAddr {
    std::env::var("BURMA_SERVER_HOST")
        .ok()
        .and_then(|host| host.parse().ok())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

#[derive(Debug, Serialize)]
pub struct ErrorInfo {
    code: &'static str,
    detail: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    settings: ServerSettings,
    /// Сервер принимает соединения.
    running: bool,
    error: Option<ErrorInfo>,
}

/// Настройки и состояние сервера для окна настроек.
#[tauri::command]
pub async fn server_status(state: State<'_, AppState>) -> Result<ServerStatus> {
    Ok(state.server.status(state.settings().server))
}

/// IPv4-адреса компьютера в домашних сетях: какой адрес вписать в телефон.
#[tauri::command]
pub async fn server_addresses() -> Result<Vec<Address>> {
    Ok(network::addresses())
}

#[tauri::command]
pub async fn set_server_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: ServerSettings,
) -> Result<ServerStatus> {
    if settings.port < 1024 {
        return Err(Error::InvalidInput("port".into()));
    }
    if settings.auth && settings.password.is_empty()
        || settings.password.chars().count() > MAX_PASSWORD
    {
        return Err(Error::InvalidInput("password".into()));
    }
    state.update_settings(|s| s.server = settings.clone())?;
    state.server.apply(&app, &settings, None);
    Ok(state.server.status(settings))
}

/// Интерфейс готов и передал строки для телефона: сервер запускается, если включён.
#[tauri::command]
pub async fn start_server(
    app: AppHandle,
    state: State<'_, AppState>,
    labels: Labels,
) -> Result<()> {
    state
        .server
        .apply(&app, &state.settings().server, Some(labels));
    Ok(())
}
