//! Отправка книг на устройство по USB, как «Отправить на устройство» в Calibre: читалки и флешки,
//! которые Windows видит как диск (drive.rs), и телефоны, планшеты, новые Kindle — по MTP
//! (Windows Portable Devices, mtp.rs).
//!
//! Устройства ищутся только по просьбе интерфейса (меню «На устройство»), не при запуске; после
//! первого поиска ядро следит за подключением и отключением (notify.rs, событие
//! `devices-changed`). Отправка — фоновое задание своей очереди (`AppState::device_jobs`):
//! копирование на телефон долгое, а задания с библиотекой не должны его ждать.

mod drive;
#[cfg(windows)]
mod mtp;
#[cfg(windows)]
mod notify;
pub mod send;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

pub use crate::config::{DeviceSettings, DeviceTarget};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::jobs::{JobInfo, Reporter};
use crate::library::paths;
use crate::state::{AppState, EVENT_JOB};
pub use send::SendResult;

/// Папка вместо устройства — для проверок без читалки и телефона.
const DEVICE_DIR_ENV: &str = "BURMA_DEVICE_DIR";
pub const EVENT_DEVICES_CHANGED: &str = "devices-changed";
/// Самая длинная часть пути папки на устройстве.
const MAX_FOLDER_PART: usize = 100;

/// Вид устройства: от него зависят папка по умолчанию и форматы.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// Телефон или планшет: читалки на них (MoonReader и другие) открывают всё.
    Phone,
    Kindle,
    Kobo,
    PocketBook,
    /// Другая читалка или флешка.
    Drive,
}

/// Форматы по предпочтению для телефона и читалок, которые читают всё: EPUB — лучший,
/// PDF и комиксы — последними (форматы, которых здесь нет, идут после них).
const PREFERRED: [Format; 9] = [
    Format::Epub,
    Format::Fb2,
    Format::Fbz,
    Format::Azw3,
    Format::Mobi,
    Format::Azw,
    Format::Prc,
    Format::Pdf,
    Format::Cbz,
];

impl Kind {
    pub fn default_folder(self) -> &'static str {
        match self {
            Self::Kindle => "documents",
            _ => "Books",
        }
    }

    /// Форматы, которые устройство читает, по предпочтению (по кабелю Kindle не берёт EPUB и FB2).
    pub fn formats(self) -> Vec<Format> {
        match self {
            Self::Kindle => vec![
                Format::Azw3,
                Format::Mobi,
                Format::Azw,
                Format::Prc,
                Format::Pdf,
            ],
            Self::Kobo => vec![Format::Epub, Format::Pdf, Format::Cbz],
            Self::Phone | Self::PocketBook | Self::Drive => {
                let mut all = PREFERRED.to_vec();
                all.extend(Format::ALL.into_iter().filter(|f| !PREFERRED.contains(f)));
                all
            }
        }
    }

    /// Вид по производителю, названию устройства или метке диска (планшеты Fire — не Kindle:
    /// это Android).
    fn guess(text: &str) -> Option<Self> {
        let text = text.to_lowercase();
        let pocketbook_label = text
            .strip_prefix("pb")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        if text.contains("kindle") && !text.contains("fire") {
            Some(Self::Kindle)
        } else if text.contains("kobo") {
            Some(Self::Kobo)
        } else if text.contains("pocketbook") || pocketbook_label {
            Some(Self::PocketBook)
        } else {
            None
        }
    }
}

/// Хранилище устройства: память телефона, карта; у диска — один корень (id пустой).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    pub id: String,
    pub name: String,
    pub free: Option<u64>,
    pub capacity: Option<u64>,
}

/// Где устройство: папка (диск, проверочная папка) или устройство MTP.
#[derive(Debug, Clone)]
enum Location {
    Dir(PathBuf),
    #[cfg_attr(not(windows), allow(dead_code))]
    Mtp(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// «drive:<серийный номер тома>», «mtp:<устройство PnP>» или «dir:<папка>».
    pub id: String,
    /// Название устройства или метка диска (у диска может быть пустым).
    pub name: String,
    /// Буква диска («E:»), если устройство — диск.
    pub drive: Option<String>,
    pub kind: Kind,
    /// Пусто у телефона, который не открыл память (заблокирован или не в режиме передачи файлов).
    pub storages: Vec<Storage>,
    /// Куда отправлять: сохранённое хранилище и папка или по умолчанию.
    pub storage: String,
    pub folder: String,
    #[serde(skip)]
    location: Location,
}

impl Device {
    /// Название для сообщений: имя или буква диска.
    pub fn label(&self) -> String {
        match (&self.drive, self.name.is_empty()) {
            (Some(drive), true) => drive.clone(),
            _ => self.name.clone(),
        }
    }

    /// Сохранённые хранилище и папка (хранилище — если оно ещё есть), иначе по умолчанию.
    fn apply(&mut self, settings: &DeviceSettings) {
        let saved = settings.targets.get(&self.id);
        self.storage = saved
            .map(|t| &t.storage)
            .filter(|id| self.storages.iter().any(|s| &s.id == *id))
            .or_else(|| self.storages.first().map(|s| &s.id))
            .cloned()
            .unwrap_or_default();
        self.folder = saved
            .map(|t| t.folder.clone())
            .unwrap_or_else(|| self.kind.default_folder().to_string());
    }
}

fn test_dir() -> Option<PathBuf> {
    std::env::var_os(DEVICE_DIR_ENV)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

impl Device {
    /// Папка как устройство (`BURMA_DEVICE_DIR`, тесты): вид — по папкам в ней, как у диска.
    pub fn folder(dir: PathBuf) -> Self {
        let name = dir.file_name().map_or_else(
            || dir.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let (free, capacity) = drive::space(&dir).unzip();
        Self {
            id: format!("dir:{}", dir.display()),
            name,
            drive: None,
            kind: drive::kind_of(&dir, ""),
            storages: vec![Storage {
                id: String::new(),
                name: String::new(),
                free,
                capacity,
            }],
            storage: String::new(),
            folder: String::new(),
            location: Location::Dir(dir),
        }
    }
}

/// Подключённые устройства: проверочная папка, диски, устройства MTP.
pub fn list(settings: &DeviceSettings) -> Vec<Device> {
    let mut devices: Vec<Device> = test_dir().map(Device::folder).into_iter().collect();
    devices.extend(drive::list());
    #[cfg(windows)]
    devices.extend(mtp::list());
    for device in &mut devices {
        device.apply(settings);
    }
    devices
}

/// Устройство по id (без хранилищ у MTP: их откроет отправка).
fn locate(id: &str) -> Result<Device> {
    if let Some(path) = id.strip_prefix("dir:") {
        return test_dir()
            .filter(|dir| dir.display().to_string() == path)
            .map(Device::folder)
            .ok_or(Error::DeviceGone);
    }
    if id.starts_with("drive:") {
        return drive::list()
            .into_iter()
            .find(|d| d.id == id)
            .ok_or(Error::DeviceGone);
    }
    #[cfg(windows)]
    if let Some(pnp) = id.strip_prefix("mtp:") {
        return mtp::describe(pnp);
    }
    Err(Error::DeviceGone)
}

/// Папка на устройстве: части через «/», без пустых, «.» и «..», запрещённые знаки — «_».
pub fn clean_folder(folder: &str) -> String {
    folder
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .map(|p| paths::sanitize(p, MAX_FOLDER_PART, "_"))
        .collect::<Vec<_>>()
        .join("/")
}

/// Вложенные папки `path` в хранилище (для выбора папки).
fn folders(device: &str, storage: &str, path: &str) -> Result<Vec<String>> {
    match locate(device)?.location {
        Location::Dir(root) => drive::folders(&root, path),
        #[cfg(windows)]
        Location::Mtp(pnp) => mtp::folders(&pnp, storage, path),
        #[cfg(not(windows))]
        Location::Mtp(_) => {
            let _ = storage;
            Err(Error::DeviceGone)
        }
    }
}

/// Задания отправки сообщают о себе, как остальные, но библиотеку не меняют: событие
/// library-changed после них не нужно.
struct SendReporter(AppHandle);

impl Reporter for SendReporter {
    fn update(&self, info: &JobInfo) {
        let _ = self.0.emit(EVENT_JOB, info);
    }

    fn library_changed(&self) {}
}

/// Слежение за подключением устройств — с первого поиска.
#[derive(Default)]
pub struct Service {
    watching: AtomicBool,
}

impl Service {
    fn watch(&self, app: &AppHandle) {
        if !self.watching.swap(true, Ordering::Relaxed) {
            #[cfg(windows)]
            notify::start(app.clone());
            #[cfg(not(windows))]
            let _ = app;
        }
    }
}

#[tauri::command]
pub async fn devices(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<Device>> {
    state.devices.watch(&app);
    let settings = state.settings().devices;
    tauri::async_runtime::spawn_blocking(move || list(&settings))
        .await
        .map_err(|e| Error::Other(e.to_string()))
}

#[tauri::command]
pub async fn device_folders(device: String, storage: String, path: String) -> Result<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || folders(&device, &storage, &clean_folder(&path)))
        .await
        .map_err(|e| Error::Other(e.to_string()))?
}

/// Запоминает хранилище и папку устройства; ответ — папка, как её запомнили.
#[tauri::command]
pub fn set_device_target(
    state: State<'_, AppState>,
    device: String,
    storage: String,
    folder: String,
) -> Result<String> {
    let folder = clean_folder(&folder);
    let target = DeviceTarget {
        storage,
        folder: folder.clone(),
    };
    state.update_settings(|s| {
        s.devices.targets.insert(device, target);
    })?;
    Ok(folder)
}

/// Настройки отправки для окна настроек.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceOptions {
    pub embed_metadata: bool,
}

#[tauri::command]
pub fn device_options(state: State<'_, AppState>) -> DeviceOptions {
    DeviceOptions {
        embed_metadata: state.settings().devices.embed_metadata,
    }
}

#[tauri::command]
pub fn set_device_options(
    state: State<'_, AppState>,
    options: DeviceOptions,
) -> Result<DeviceOptions> {
    state.update_settings(|s| s.devices.embed_metadata = options.embed_metadata)?;
    Ok(device_options(state))
}

/// Отправка книг фоновым заданием (итог — SendResult).
#[tauri::command]
pub fn send_to_device(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    device: String,
    storage: String,
    folder: String,
) -> Result<u64> {
    let lib = state.library()?;
    let folder = clean_folder(&folder);
    let target = DeviceTarget {
        storage: storage.clone(),
        folder: folder.clone(),
    };
    let key = device.clone();
    let mut embed = true;
    state.update_settings(|s| {
        s.devices.targets.insert(key, target);
        embed = s.devices.embed_metadata;
    })?;
    state.device_jobs.submit(
        Arc::new(SendReporter(app)),
        "sendToDevice",
        Box::new(move |job| {
            let result = send::run(
                &lib,
                &ids,
                &device,
                &storage,
                &folder,
                embed,
                &mut |done, total| job.progress(done, total),
            )?;
            serde_json::to_value(result).map_err(|e| Error::Other(e.to_string()))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_folder() {
        assert_eq!(
            clean_folder(" Books / Новые\\\\Фантастика "),
            "Books/Новые/Фантастика"
        );
        assert_eq!(clean_folder("../a/./b//"), "a/b");
        assert_eq!(clean_folder("Что?"), "Что_");
        assert_eq!(clean_folder(""), "");
    }

    #[test]
    fn kinds_pick_folders_and_formats() {
        assert_eq!(Kind::guess("Amazon Kindle"), Some(Kind::Kindle));
        assert_eq!(Kind::guess("Amazon Kindle Fire HD"), None);
        assert_eq!(Kind::guess("PocketBook 628"), Some(Kind::PocketBook));
        assert_eq!(Kind::guess("PB632"), Some(Kind::PocketBook));
        assert_eq!(Kind::guess("KOBOeReader"), Some(Kind::Kobo));
        assert_eq!(Kind::guess("Pixel 7"), None);
        assert_eq!(Kind::Kindle.default_folder(), "documents");
        assert_eq!(Kind::Phone.default_folder(), "Books");
        assert!(!Kind::Kindle.formats().contains(&Format::Epub));
        assert_eq!(Kind::Phone.formats()[0], Format::Epub);
        assert_eq!(Kind::Phone.formats().len(), Format::ALL.len());
    }

    #[test]
    fn applies_saved_target() {
        let mut device = Device::folder(std::env::temp_dir());
        let mut settings = DeviceSettings::default();
        device.apply(&settings);
        assert_eq!(device.folder, "Books");
        assert_eq!(device.storage, "");
        settings.targets.insert(
            device.id.clone(),
            DeviceTarget {
                storage: "нет такого".into(),
                folder: "Книги".into(),
            },
        );
        device.apply(&settings);
        assert_eq!(device.folder, "Книги");
        // Хранилища нет (другая карта) — первое.
        assert_eq!(device.storage, "");
    }
}
