//! Ошибки ядра.
//!
//! Во фронтенд ошибка уходит как `{ code, detail }`: текст для пользователя берётся
//! по `code` из src/lib/i18n, `detail` — технические подробности.

use serde::ser::{Serialize, SerializeStruct, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("xml: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("pdf: {0}")]
    Pdf(#[from] lopdf::Error),
    #[error("image: {0}")]
    Image(#[from] image::ImageError),
    #[error("invalid book: {0}")]
    InvalidBook(String),
    #[error("unsupported format")]
    UnsupportedFormat,
    #[error("the book is protected by DRM")]
    Drm,
    #[error("the folder contains a Calibre library")]
    CalibreLibrary,
    #[error("the library was created by a newer version of BurmaReader")]
    LibraryTooNew,
    #[error("library is not available: {0}")]
    LibraryUnavailable(String),
    #[error("an import is already running")]
    ImportRunning,
    #[error("background jobs are running")]
    JobsRunning,
    #[error("cancelled")]
    Cancelled,
    #[error("not found")]
    NotFound,
    #[error("invalid value: {0}")]
    InvalidInput(String),
    #[error("a column with this name already exists")]
    LabelTaken,
    #[error("invalid regular expression: {0}")]
    InvalidRegex(String),
    #[error("no cover")]
    NoCover,
    /// Файл — не резервная копия MoonReader (или испорчен).
    #[error("not a MoonReader backup: {0}")]
    MoonBackup(String),
    /// Порт сервера занят другой программой (или зарезервирован Windows).
    #[error("port {0} is busy")]
    PortBusy(u16),
    /// Нет связи с сервером: сеть, имя сервера, время ожидания, TLS.
    #[error("network: {0}")]
    Network(String),
    /// Сервер ответил кодом ошибки HTTP.
    #[error("HTTP status {0}")]
    HttpStatus(u16),
    /// Ответ сервера не разобран.
    #[error("bad response: {0}")]
    BadResponse(String),
    /// В каталоге OPDS нет поиска.
    #[error("the OPDS catalog has no search")]
    OpdsNoSearch,
    /// Устройство отключили (или его нет).
    #[error("the device is not connected")]
    DeviceGone,
    /// Телефон не открыл память: заблокирован или не в режиме передачи файлов.
    #[error("the device storage is not available")]
    DeviceLocked,
    /// На устройстве не хватает места (сколько байт недостаёт).
    #[error("not enough space on the device: {0} more bytes needed")]
    DeviceFull(u64),
    /// Устройство MTP ответило ошибкой.
    #[error("device: {0}")]
    Device(String),
    /// Папку нельзя отслеживать (код — ключ в t.errors).
    #[error("the folder cannot be watched: {0}")]
    WatchFolder(&'static str),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Код ошибки для фронтенда (ключ в t.errors).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Db(_) => "db",
            Self::Io(_) => "io",
            Self::Zip(_) | Self::Xml(_) | Self::Pdf(_) | Self::InvalidBook(_) => "invalid_book",
            Self::Image(_) => "invalid_image",
            Self::UnsupportedFormat => "unsupported_format",
            Self::Drm => "drm",
            Self::CalibreLibrary => "calibre_library",
            Self::LibraryTooNew => "library_too_new",
            Self::LibraryUnavailable(_) => "library_unavailable",
            Self::ImportRunning => "import_running",
            Self::JobsRunning => "jobs_running",
            Self::Cancelled => "cancelled",
            Self::NotFound => "not_found",
            Self::InvalidInput(_) => "invalid_input",
            Self::LabelTaken => "label_taken",
            Self::InvalidRegex(_) => "invalid_regex",
            Self::NoCover => "no_cover",
            Self::MoonBackup(_) => "moon_backup",
            Self::PortBusy(_) => "port_busy",
            Self::WatchFolder(code) => code,
            Self::Network(_) => "network",
            Self::HttpStatus(401 | 403) => "access_denied",
            Self::HttpStatus(429) => "rate_limited",
            Self::HttpStatus(_) => "http_status",
            Self::BadResponse(_) => "bad_response",
            Self::OpdsNoSearch => "opds_no_search",
            Self::DeviceGone => "device_gone",
            Self::DeviceLocked => "device_locked",
            Self::DeviceFull(_) => "device_full",
            Self::Device(_) => "device",
            Self::Other(_) => "other",
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("Error", 2)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("detail", &self.to_string())?;
        s.end()
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
