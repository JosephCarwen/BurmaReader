//! Рендер первой страницы PDF встроенным в Windows движком (Windows.Data.Pdf).
//! Отдельных библиотек и бинарников для этого не нужно.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::core::HSTRING;

use crate::error::{Error, Result};

/// Рендер строго по одному: при параллельном рендере из нескольких потоков процесс
/// падает при выходе (проверено на Windows 10 19045).
static RENDER_LOCK: Mutex<()> = Mutex::new(());

/// PNG первой страницы высотой `height` пикселей.
pub fn render_first_page(path: &Path, height: u32) -> Result<Vec<u8>> {
    let _serial = RENDER_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // Guard объявлен первым: все объекты WinRT внутри render() освобождаются раньше RoUninitialize.
    let Some(_apartment) = Apartment::enter() else {
        return Err(Error::Other(
            "pdf render: thread is already in a multithreaded apartment".into(),
        ));
    };
    render(path, height).map_err(|e| Error::Other(format!("pdf render: {e}")))
}

/// Однопоточный апартамент WinRT на время рендера.
///
/// Рендер страницы в многопоточном апартаменте (MTA) оставляет что-то, из-за чего процесс
/// падает при выходе (STATUS_ACCESS_VIOLATION). В STA такого нет, поэтому рендерим только в STA,
/// а в потоке, уже инициализированном как MTA, не рендерим вовсе.
struct Apartment;

impl Apartment {
    fn enter() -> Option<Self> {
        // SAFETY: вызов без указателей, только инициализация апартамента потока.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }
            .is_ok()
            .then_some(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: парный вызов к успешному RoInitialize в этом же потоке.
        unsafe { RoUninitialize() };
    }
}

fn render(path: &Path, height: u32) -> windows::core::Result<Vec<u8>> {
    let absolute = std::path::absolute(path)
        .map_err(|e| windows::core::Error::new(windows::core::HRESULT(-1), e.to_string()))?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(absolute.as_path()))?.join()?;
    let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    if document.PageCount()? == 0 {
        return Err(windows::core::Error::new(
            windows::core::HRESULT(-1),
            "empty document",
        ));
    }
    let page = document.GetPage(0)?;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationHeight(height)?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    let size = u32::try_from(stream.Size()?).unwrap_or(u32::MAX);
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}
