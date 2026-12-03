//! Метаданные из интернета: поиск книги в источниках (Fantlab, Google Books, Open Library,
//! свой каталог OPDS) параллельно и в фоне. Каждый источник присылает свои результаты, как только
//! ответит; запросы уходят только по команде из окна поиска.
//!
//! Обложки кандидатов скачивает ядро (протокол cover: `/online/<поиск>/<номер>`): адреса
//! во фронтенд не уходят, и фронтенд может получить только обложку из своего поиска.

mod clean;
mod fantlab;
mod google;
mod http;
mod opds;
mod openlibrary;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::ipc::Channel;

pub use crate::config::OnlineSettings;
use crate::error::{Error, Result};
use crate::state::AppState;

/// Что ищем: поля редактора книги.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    pub title: String,
    pub authors: Vec<String>,
    pub isbn: Option<String>,
}

impl Query {
    /// Проверенный ISBN (как ISBN-13).
    fn isbn(&self) -> Option<String> {
        self.isbn.as_deref().and_then(clean::isbn)
    }

    fn title(&self) -> String {
        crate::text::clean(&self.title)
    }

    /// Фамилия первого автора: «Толстой, Лев» и «Лев Толстой» → «Толстой».
    fn surname(&self) -> Option<&str> {
        let author = self.authors.first()?.trim();
        let name = match author.split_once(',') {
            Some((last, _)) => last.trim(),
            None => author.split_whitespace().last()?,
        };
        (!name.is_empty()).then_some(name)
    }

    /// Название и фамилия автора одной строкой (без названия — пусто: по одному автору
    /// источники находят что угодно).
    fn terms(&self) -> String {
        let title = self.title();
        match self.surname() {
            Some(surname) if !title.is_empty() => format!("{title} {surname}"),
            _ => title,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Fantlab,
    Google,
    OpenLibrary,
    Opds,
}

impl Source {
    pub const ALL: [Source; 4] = [
        Source::Fantlab,
        Source::Google,
        Source::OpenLibrary,
        Source::Opds,
    ];

    /// Имя в настройках (`OnlineSettings::disabled`) — как в сериализации.
    pub fn id(self) -> &'static str {
        match self {
            Source::Fantlab => "fantlab",
            Source::Google => "google",
            Source::OpenLibrary => "openLibrary",
            Source::Opds => "opds",
        }
    }
}

/// Обложка кандидата на сервере источника.
#[derive(Debug, Clone)]
struct RemoteCover {
    url: String,
    auth: Option<http::Auth>,
    /// Google вместо отсутствующей обложки отдаёт заглушку PNG: годится только JPEG.
    jpeg_only: bool,
}

impl RemoteCover {
    fn new(url: String) -> Self {
        Self {
            url,
            auth: None,
            jpeg_only: false,
        }
    }
}

/// Найденная книга.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Номер в поиске: по нему фронтенд просит обложку.
    pub key: u32,
    pub title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub tags: Vec<String>,
    pub publisher: Option<String>,
    /// «ГГГГ-ММ-ДД», «ГГГГ-ММ» или год.
    pub published: Option<String>,
    /// Код языка из двух букв.
    pub language: Option<String>,
    /// ISBN-13 без дефисов.
    pub isbn: Option<String>,
    /// Простой текст, абзацы через пустую строку.
    pub description: Option<String>,
    /// Страница книги на сайте источника.
    pub url: Option<String>,
    pub has_cover: bool,
    /// Насколько похожа на искомую книгу: больше — ближе.
    pub score: f64,
    #[serde(skip)]
    cover: Option<RemoteCover>,
}

/// Сообщения поиска фронтенду.
#[derive(Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    /// Источник ответил; `name` — название каталога OPDS.
    Found {
        source: Source,
        name: Option<String>,
        candidates: Vec<Candidate>,
    },
    Failed {
        source: Source,
        error: Error,
    },
    /// Ответили все источники.
    Done,
}

/// Поиск запущен: его номер и источники, которые ищут.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub id: u64,
    pub sources: Vec<Source>,
}

/// Картинка обложки кандидата.
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

struct CoverSlot {
    remote: RemoteCover,
    /// Скачанная картинка; замок держится, пока она качается (второй запрос ждёт первый).
    image: Mutex<Option<Arc<Image>>>,
}

struct Search {
    id: u64,
    cancelled: AtomicBool,
    next_key: AtomicU32,
    covers: Mutex<HashMap<u32, Arc<CoverSlot>>>,
}

impl Search {
    /// Номер кандидата и его обложка.
    fn add(&self, cover: Option<RemoteCover>) -> u32 {
        let key = self.next_key.fetch_add(1, Ordering::Relaxed);
        if let Some(remote) = cover {
            let slot = Arc::new(CoverSlot {
                remote,
                image: Mutex::new(None),
            });
            lock(&self.covers).insert(key, slot);
        }
        key
    }
}

/// Открытых поисков не больше: окно, которое не закрыло поиск, не копит обложки.
const KEEP: usize = 4;

/// Поиски, открытые в интерфейсе.
#[derive(Default)]
pub struct Service {
    next: AtomicU64,
    searches: Mutex<VecDeque<Arc<Search>>>,
}

impl Service {
    /// Запускает поиск во всех включённых источниках; сообщения — в `send` из потоков источников.
    pub fn start(
        &self,
        settings: &OnlineSettings,
        query: Query,
        send: impl Fn(Event) + Send + Sync + 'static,
    ) -> Started {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let search = Arc::new(Search {
            id,
            cancelled: AtomicBool::new(false),
            next_key: AtomicU32::new(0),
            covers: Mutex::default(),
        });
        {
            let mut searches = lock(&self.searches);
            searches.push_back(search.clone());
            while searches.len() > KEEP {
                if let Some(old) = searches.pop_front() {
                    old.cancelled.store(true, Ordering::Relaxed);
                }
            }
        }
        let sources = enabled(settings);
        let send: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(send);
        if sources.is_empty() {
            send(Event::Done);
            return Started { id, sources };
        }
        let query = Arc::new(query);
        let opds_url: Arc<str> = settings.opds_url.trim().into();
        let left = Arc::new(AtomicUsize::new(sources.len()));
        for &source in &sources {
            let finish = {
                let (search, send, left) = (search.clone(), send.clone(), left.clone());
                Arc::new(move |event: Event| {
                    if search.cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    send(event);
                    if left.fetch_sub(1, Ordering::AcqRel) == 1 {
                        send(Event::Done);
                    }
                })
            };
            let (search, query, opds_url, done) = (
                search.clone(),
                query.clone(),
                opds_url.clone(),
                finish.clone(),
            );
            let spawned = thread::Builder::new()
                .name(format!("online-{}", source.id()))
                .spawn(move || {
                    let event = match run(source, &query, &opds_url, &search.cancelled) {
                        Ok((name, mut candidates)) => {
                            rank(&query, &mut candidates);
                            for c in &mut candidates {
                                let cover = c.cover.take();
                                c.has_cover = cover.is_some();
                                c.key = search.add(cover);
                            }
                            Event::Found {
                                source,
                                name,
                                candidates,
                            }
                        }
                        Err(error) => Event::Failed { source, error },
                    };
                    done(event);
                });
            if let Err(e) = spawned {
                finish(Event::Failed {
                    source,
                    error: e.into(),
                });
            }
        }
        Started { id, sources }
    }

    /// Окно поиска закрыто: результаты, которые ещё придут, не нужны, обложки забываются.
    pub fn close(&self, id: u64) {
        let mut searches = lock(&self.searches);
        if let Some(pos) = searches.iter().position(|s| s.id == id)
            && let Some(search) = searches.remove(pos)
        {
            search.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Обложка кандидата: скачивается при первом запросе, потом — из памяти.
    pub fn cover(&self, search: u64, key: u32) -> Result<Arc<Image>> {
        let slot = {
            let searches = lock(&self.searches);
            searches
                .iter()
                .find(|s| s.id == search)
                .and_then(|s| lock(&s.covers).get(&key).cloned())
        }
        .ok_or(Error::NotFound)?;
        let mut image = lock(&slot.image);
        if let Some(image) = image.as_ref() {
            return Ok(image.clone());
        }
        let downloaded = Arc::new(download(&slot.remote)?);
        *image = Some(downloaded.clone());
        Ok(downloaded)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Включённые источники; каталог OPDS — только если задан его адрес.
fn enabled(settings: &OnlineSettings) -> Vec<Source> {
    Source::ALL
        .into_iter()
        .filter(|s| !settings.disabled.iter().any(|d| d == s.id()))
        .filter(|s| *s != Source::Opds || !settings.opds_url.trim().is_empty())
        .collect()
}

fn run(
    source: Source,
    query: &Query,
    opds_url: &str,
    cancel: &AtomicBool,
) -> Result<(Option<String>, Vec<Candidate>)> {
    match source {
        Source::Fantlab => Ok((None, fantlab::search(query, cancel)?)),
        Source::Google => Ok((None, google::search(query, cancel)?)),
        Source::OpenLibrary => Ok((None, openlibrary::search(query, cancel)?)),
        Source::Opds => {
            let (name, candidates) = opds::search(opds_url, query, cancel)?;
            Ok((Some(name), candidates))
        }
    }
}

/// Сначала самые похожие; при равенстве — порядок источника (его релевантность).
fn rank(query: &Query, candidates: &mut [Candidate]) {
    for c in candidates.iter_mut() {
        c.score = clean::score(query, c);
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
}

/// Подробности кандидатов — параллельно, по потоку на кандидата (их не больше пяти).
fn parallel<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let f = &f;
    thread::scope(|s| {
        let handles: Vec<_> = items
            .into_iter()
            .map(|item| s.spawn(move || f(item)))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// Ответы нескольких запросов к источнику — по порядку запросов, без повторов по ключу;
/// ошибка — только если не удался ни один запрос.
fn merge<T, K: PartialEq>(
    results: Vec<Result<Vec<T>>>,
    key: impl Fn(&T) -> Option<K>,
) -> Result<Vec<T>> {
    let mut found = Vec::new();
    let mut keys = Vec::new();
    let mut error = None;
    let mut answered = false;
    for result in results {
        match result {
            Ok(items) => {
                answered = true;
                for item in items {
                    if let Some(k) = key(&item) {
                        if keys.contains(&k) {
                            continue;
                        }
                        keys.push(k);
                    }
                    found.push(item);
                }
            }
            Err(e) => error = Some(e),
        }
    }
    match error {
        Some(e) if !answered => Err(e),
        _ => Ok(found),
    }
}

fn download(remote: &RemoteCover) -> Result<Image> {
    let (bytes, _) = http::get(
        &remote.url,
        "image/*",
        remote.auth.as_ref(),
        http::IMAGE_LIMIT,
    )?;
    let mime = sniff(&bytes).ok_or(Error::NoCover)?;
    if remote.jpeg_only && mime != "image/jpeg" {
        return Err(Error::NoCover);
    }
    Ok(Image { bytes, mime })
}

/// Тип картинки по первым байтам; не картинка (страница ошибки) — None.
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() > 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

#[tauri::command]
pub fn online_search(state: State<'_, AppState>, query: Query, channel: Channel<Event>) -> Started {
    let settings = state.settings().online;
    state.online.start(&settings, query, move |event| {
        let _ = channel.send(event);
    })
}

#[tauri::command]
pub fn online_close(state: State<'_, AppState>, id: u64) {
    state.online.close(id);
}

#[tauri::command]
pub fn online_settings(state: State<'_, AppState>) -> OnlineSettings {
    state.settings().online
}

#[tauri::command]
pub fn set_online_settings(
    state: State<'_, AppState>,
    settings: OnlineSettings,
) -> Result<OnlineSettings> {
    let mut settings = settings;
    settings.opds_url = settings.opds_url.trim().to_string();
    let scheme = settings
        .opds_url
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase());
    if !settings.opds_url.is_empty() && !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err(Error::InvalidInput("opdsUrl".into()));
    }
    settings.disabled.sort();
    settings.disabled.dedup();
    state.update_settings(|s| s.online = settings.clone())?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surname_and_terms() {
        let q = |title: &str, author: &str| Query {
            title: title.into(),
            authors: vec![author.into()],
            isbn: None,
        };
        assert_eq!(q("Т", "Лев Николаевич Толстой").surname(), Some("Толстой"));
        assert_eq!(q("Т", "Толстой, Лев").surname(), Some("Толстой"));
        assert_eq!(
            q(" Пикник  на обочине ", "Аркадий Стругацкий").terms(),
            "Пикник на обочине Стругацкий"
        );
        assert_eq!(q("", "Аркадий Стругацкий").terms(), "");
    }

    #[test]
    fn sniffs_images() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<html>"), None);
    }

    #[test]
    fn disabled_sources_and_empty_catalog_are_skipped() {
        let mut settings = OnlineSettings::default();
        assert_eq!(
            enabled(&settings),
            [Source::Fantlab, Source::Google, Source::OpenLibrary]
        );
        settings.opds_url = "http://example.org/opds".into();
        settings.disabled = vec!["google".into()];
        assert_eq!(
            enabled(&settings),
            [Source::Fantlab, Source::OpenLibrary, Source::Opds]
        );
    }

    #[test]
    fn merges_answers() {
        let results: Vec<Result<Vec<(u8, char)>>> = vec![
            Ok(vec![(1, 'a'), (2, 'b')]),
            Err(Error::Network("x".into())),
            Ok(vec![(2, 'c'), (3, 'd')]),
        ];
        let merged = merge(results, |(k, _)| Some(*k)).unwrap();
        assert_eq!(merged, [(1, 'a'), (2, 'b'), (3, 'd')]);
        let failed: Vec<Result<Vec<u8>>> = vec![Err(Error::Network("x".into()))];
        assert!(merge(failed, |_| None::<u8>).is_err());
        assert!(
            merge(Vec::<Result<Vec<u8>>>::new(), |_| None::<u8>)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn nothing_enabled_finishes_at_once() {
        let settings = OnlineSettings {
            disabled: Source::ALL.iter().map(|s| s.id().to_string()).collect(),
            opds_url: String::new(),
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        Service::default().start(&settings, Query::default(), move |e| {
            sink.lock().unwrap().push(e)
        });
        assert!(matches!(events.lock().unwrap().as_slice(), [Event::Done]));
    }
}
