//! Когда интерфейс в последний раз просил данные (список, обложки, файлы книги). Фоновая запись
//! metadata.opf ждёт паузы, чтобы не занимать диск, пока пользователь листает и ищет: на HDD
//! её запись тысяч файлов задерживала загрузку обложек на секунды.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static LAST_MS: AtomicU64 = AtomicU64::new(0);

fn elapsed_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Интерфейс что-то запросил.
pub fn touch() {
    LAST_MS.store(elapsed_ms(), Ordering::Relaxed);
}

/// Прошло ли `quiet` с последнего запроса интерфейса.
pub fn idle_for(quiet: Duration) -> bool {
    let quiet = u64::try_from(quiet.as_millis()).unwrap_or(u64::MAX);
    elapsed_ms().saturating_sub(LAST_MS.load(Ordering::Relaxed)) >= quiet
}
