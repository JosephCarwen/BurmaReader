//! Настройки ядра в папке конфигурации программы (%APPDATA%\\com.burmareader.desktop).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub library_path: Option<PathBuf>,
    /// Размер окна читалки при последнем закрытии.
    pub reader_window: Option<WindowSize>,
    #[serde(default)]
    pub dictionaries: DictSettings,
    #[serde(default)]
    pub server: ServerSettings,
    #[serde(default)]
    pub online: OnlineSettings,
    #[serde(default)]
    pub devices: DeviceSettings,
    /// Не искать обновления при запуске (crate::update).
    #[serde(default)]
    pub skip_update_check: bool,
}

/// Отправка на устройство (crate::device).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceSettings {
    /// Куда отправлять, по id устройства.
    pub targets: BTreeMap<String, DeviceTarget>,
    /// Вписывать в копии EPUB и FB2 метаданные и обложку библиотеки.
    pub embed_metadata: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            targets: BTreeMap::new(),
            embed_metadata: true,
        }
    }
}

/// Хранилище и папка на устройстве.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceTarget {
    /// Постоянный id хранилища MTP (память телефона, карта); у диска пусто.
    pub storage: String,
    /// Папка в хранилище, части через «/»; пусто — корень.
    pub folder: String,
}

/// Метаданные из интернета (crate::online).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OnlineSettings {
    /// Выключенные источники: fantlab, google, openLibrary, opds (строки, а не перечисление:
    /// незнакомое имя из другой версии не должно сбросить все настройки).
    pub disabled: Vec<String>,
    /// Свой каталог OPDS; пусто — нет.
    pub opds_url: String,
}

/// Сервер для телефона (crate::server): выключен — не запущен.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerSettings {
    pub enabled: bool,
    pub port: u16,
    /// Пароль HTTP Basic включён (имя пользователя любое).
    pub auth: bool,
    pub password: String,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 8181,
            auth: false,
            password: String::new(),
        }
    }
}

/// Словари: папка, выключенные словари и их порядок (пути словарей относительно папки).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DictSettings {
    pub folder: Option<PathBuf>,
    pub disabled: Vec<String>,
    pub order: Vec<String>,
}

/// Размер окна в логических пикселях и было ли оно развёрнуто.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

/// Читает настройки; повреждённый или отсутствующий файл — настройки по умолчанию.
pub fn load(path: &Path) -> Settings {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Сохраняет атомарно: пишет во временный файл и переименовывает.
pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| crate::error::Error::Other(e.to_string()))?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
