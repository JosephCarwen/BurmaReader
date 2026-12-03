//! Фоновые задания с библиотекой: массовые изменения, перенос папок, проверка, экспорт.
//!
//! Задания очереди выполняются по очереди в её потоке, чтобы запись в базу не конкурировала сама
//! с собой. О ходе работы интерфейс узнаёт из события `job`. Импорт идёт отдельно (import.rs),
//! отправка на устройство — своей очередью (`AppState::device_jobs`): долгое копирование на
//! телефон не задерживает задания с библиотекой.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{Error, Result};

/// Прогресс сообщается не чаще этого.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Об изменениях библиотеки во время долгого задания — не чаще этого.
const CHANGED_INTERVAL: Duration = Duration::from_millis(1000);
/// Сколько завершённых заданий помнить (для окна, открытого позже).
const KEEP_FINISHED: usize = 20;

/// Номера заданий общие у всех очередей: интерфейс различает задания по номеру.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobError {
    pub code: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub id: u64,
    /// Вид задания: по нему интерфейс выбирает подпись и разбирает `result`.
    pub kind: &'static str,
    pub state: JobState,
    pub done: u64,
    pub total: u64,
    pub error: Option<JobError>,
    pub result: Option<serde_json::Value>,
}

/// Куда задания сообщают о себе (в программе — события Tauri).
pub trait Reporter: Send + Sync {
    fn update(&self, info: &JobInfo);
    /// Часть изменений записана: интерфейс может перечитать список.
    fn library_changed(&self);
}

/// Работа задания: получает `Job` для прогресса и отмены, возвращает итог для интерфейса.
pub type Work = Box<dyn FnOnce(&Job) -> Result<serde_json::Value> + Send>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Выполняемое задание: прогресс и отмена.
pub struct Job {
    info: Mutex<JobInfo>,
    cancel: Arc<AtomicBool>,
    reporter: Arc<dyn Reporter>,
    last_progress: Mutex<Option<Instant>>,
    last_changed: Mutex<Option<Instant>>,
}

impl Job {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Ошибка Cancelled, если задание отменили (удобно с `?`).
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Сделано `done` из `total`; возвращает Cancelled, если задание отменили.
    pub fn progress(&self, done: u64, total: u64) -> Result<()> {
        let mut info = lock(&self.info);
        info.done = done;
        info.total = total;
        let mut last = lock(&self.last_progress);
        if done >= total || last.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) {
            *last = Some(Instant::now());
            self.reporter.update(&info);
        }
        drop(info);
        self.check()
    }

    /// Записана очередная часть изменений (сообщается не чаще CHANGED_INTERVAL).
    pub fn library_changed(&self) {
        let mut last = lock(&self.last_changed);
        if last.is_none_or(|t| t.elapsed() >= CHANGED_INTERVAL) {
            *last = Some(Instant::now());
            self.reporter.library_changed();
        }
    }
}

struct Queued {
    info: JobInfo,
    cancel: Arc<AtomicBool>,
    reporter: Arc<dyn Reporter>,
    work: Work,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Queued>,
    running: Option<(JobInfo, Arc<AtomicBool>)>,
    finished: VecDeque<JobInfo>,
    worker: bool,
}

/// Очередь заданий.
pub struct Jobs {
    inner: Mutex<Inner>,
    wake: Condvar,
    /// Имя потока очереди.
    thread: &'static str,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::named("jobs")
    }
}

impl Jobs {
    /// Очередь со своим потоком `thread`.
    pub fn named(thread: &'static str) -> Self {
        Self {
            inner: Mutex::default(),
            wake: Condvar::new(),
            thread,
        }
    }

    /// Ставит задание в очередь; возвращает его номер.
    pub fn submit(
        self: &Arc<Self>,
        reporter: Arc<dyn Reporter>,
        kind: &'static str,
        work: Work,
    ) -> Result<u64> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
        let info = JobInfo {
            id,
            kind,
            state: JobState::Queued,
            done: 0,
            total: 0,
            error: None,
            result: None,
        };
        reporter.update(&info);
        let mut inner = lock(&self.inner);
        inner.queue.push_back(Queued {
            info,
            cancel: Arc::new(AtomicBool::new(false)),
            reporter,
            work,
        });
        if !inner.worker {
            let jobs = self.clone();
            std::thread::Builder::new()
                .name(self.thread.into())
                .spawn(move || jobs.run())?;
            inner.worker = true;
        }
        drop(inner);
        self.wake.notify_one();
        Ok(id)
    }

    /// Задания в очереди, выполняемое и недавно завершённые.
    pub fn list(&self) -> Vec<JobInfo> {
        let inner = lock(&self.inner);
        inner
            .finished
            .iter()
            .cloned()
            .chain(inner.running.iter().map(|(info, _)| info.clone()))
            .chain(inner.queue.iter().map(|q| q.info.clone()))
            .collect()
    }

    /// Есть ли задания в очереди или в работе.
    pub fn busy(&self) -> bool {
        let inner = lock(&self.inner);
        inner.running.is_some() || !inner.queue.is_empty()
    }

    /// Отменяет задание: из очереди убирает сразу, выполняемое останавливается на ближайшей проверке.
    pub fn cancel(&self, id: u64) {
        let mut inner = lock(&self.inner);
        if let Some((info, cancel)) = &inner.running
            && info.id == id
        {
            cancel.store(true, Ordering::Relaxed);
            return;
        }
        if let Some(pos) = inner.queue.iter().position(|q| q.info.id == id) {
            let mut queued = inner.queue.remove(pos).expect("позиция из position");
            queued.info.state = JobState::Cancelled;
            Self::remember(&mut inner, queued.info.clone());
            drop(inner);
            queued.reporter.update(&queued.info);
        }
    }

    fn remember(inner: &mut Inner, info: JobInfo) {
        inner.finished.push_back(info);
        while inner.finished.len() > KEEP_FINISHED {
            inner.finished.pop_front();
        }
    }

    fn run(&self) {
        loop {
            let queued = {
                let mut inner = lock(&self.inner);
                loop {
                    if let Some(q) = inner.queue.pop_front() {
                        let mut info = q.info.clone();
                        info.state = JobState::Running;
                        inner.running = Some((info, q.cancel.clone()));
                        break q;
                    }
                    inner = self
                        .wake
                        .wait(inner)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let mut info = queued.info;
            info.state = JobState::Running;
            queued.reporter.update(&info);
            let job = Job {
                info: Mutex::new(info),
                cancel: queued.cancel,
                reporter: queued.reporter.clone(),
                last_progress: Mutex::new(None),
                last_changed: Mutex::new(None),
            };
            let outcome = catch_unwind(AssertUnwindSafe(|| (queued.work)(&job)));
            let cancelled = job.cancelled();
            let mut info = job
                .info
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner);
            match outcome {
                Ok(Ok(result)) => {
                    info.state = if cancelled {
                        JobState::Cancelled
                    } else {
                        JobState::Done
                    };
                    info.result = Some(result);
                }
                Ok(Err(Error::Cancelled)) => info.state = JobState::Cancelled,
                Ok(Err(e)) => {
                    info.state = JobState::Failed;
                    info.error = Some(JobError {
                        code: e.code(),
                        detail: e.to_string(),
                    });
                }
                Err(_) => {
                    info.state = JobState::Failed;
                    info.error = Some(JobError {
                        code: "other",
                        detail: "panic".into(),
                    });
                }
            }
            {
                let mut inner = lock(&self.inner);
                inner.running = None;
                Self::remember(&mut inner, info.clone());
            }
            queued.reporter.update(&info);
            queued.reporter.library_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct Recorder(Mutex<mpsc::Sender<(u64, JobState, u64)>>);

    impl Reporter for Recorder {
        fn update(&self, info: &JobInfo) {
            let _ = lock(&self.0).send((info.id, info.state, info.done));
        }
        fn library_changed(&self) {}
    }

    fn wait_state(rx: &mpsc::Receiver<(u64, JobState, u64)>, id: u64, state: JobState) {
        loop {
            let (got, s, _) = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("задание не сообщило о себе");
            if got == id && s == state {
                return;
            }
        }
    }

    #[test]
    fn runs_in_order_reports_and_cancels() {
        let jobs = Arc::new(Jobs::default());
        let (tx, rx) = mpsc::channel();
        let reporter: Arc<dyn Reporter> = Arc::new(Recorder(Mutex::new(tx)));
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let gate = Mutex::new(gate_rx);
        // Первое задание ждёт сигнала: второе стоит в очереди, третье отменят в работе.
        let first = jobs
            .submit(
                reporter.clone(),
                "test",
                Box::new(move |job| {
                    lock(&gate).recv().ok();
                    job.progress(1, 1)?;
                    Ok(serde_json::json!({ "n": 1 }))
                }),
            )
            .unwrap();
        let second = jobs
            .submit(
                reporter.clone(),
                "test",
                Box::new(|_| Ok(serde_json::Value::Null)),
            )
            .unwrap();
        wait_state(&rx, first, JobState::Running);
        assert!(jobs.busy());
        jobs.cancel(second);
        wait_state(&rx, second, JobState::Cancelled);
        gate_tx.send(()).unwrap();
        wait_state(&rx, first, JobState::Done);

        let third = jobs
            .submit(
                reporter.clone(),
                "test",
                Box::new(|job| {
                    for i in 0.. {
                        job.progress(i, u64::MAX)?;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(serde_json::Value::Null)
                }),
            )
            .unwrap();
        wait_state(&rx, third, JobState::Running);
        jobs.cancel(third);
        wait_state(&rx, third, JobState::Cancelled);

        let failing = jobs
            .submit(reporter, "test", Box::new(|_| Err(Error::NotFound)))
            .unwrap();
        wait_state(&rx, failing, JobState::Failed);
        let list = jobs.list();
        let done = list.iter().find(|j| j.id == first).unwrap();
        assert_eq!(done.result, Some(serde_json::json!({ "n": 1 })));
        let failed = list.iter().find(|j| j.id == failing).unwrap();
        assert_eq!(failed.error.as_ref().unwrap().code, "not_found");
        assert!(!jobs.busy());
    }
}
