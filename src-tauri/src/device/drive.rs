//! Читалки и флешки, которые Windows видит как съёмный диск: PocketBook, Kobo, старые Kindle.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::send::{CHUNK, Existing, Target, pump};
use super::{Device, Kind, Location, Storage};
use crate::error::{Error, Result};

/// Вид читалки по папкам в корне и метке диска.
pub(super) fn kind_of(root: &Path, label: &str) -> Kind {
    if root.join(".kobo").is_dir() {
        Kind::Kobo
    } else if root.join("documents").is_dir() && root.join("system").is_dir() {
        Kind::Kindle
    } else {
        Kind::guess(label).unwrap_or(Kind::Drive)
    }
}

/// Съёмные диски с носителем (пустой картридер не в счёт).
pub(super) fn list() -> Vec<Device> {
    imp::removable()
        .into_iter()
        .map(|v| {
            let root = PathBuf::from(format!("{}:\\", v.letter));
            let (free, capacity) = space(&root).unzip();
            Device {
                id: format!("drive:{:08X}", v.serial),
                kind: kind_of(&root, &v.label),
                name: v.label,
                drive: Some(format!("{}:", v.letter)),
                storages: vec![Storage {
                    id: String::new(),
                    name: String::new(),
                    free,
                    capacity,
                }],
                storage: String::new(),
                folder: String::new(),
                location: Location::Dir(root),
            }
        })
        .collect()
}

/// Свободное место и объём диска, на котором лежит `path`.
pub(super) fn space(path: &Path) -> Option<(u64, u64)> {
    imp::space(path)
}

fn join(root: &Path, folder: &str) -> PathBuf {
    folder
        .split('/')
        .filter(|p| !p.is_empty())
        .fold(root.to_path_buf(), |p, part| p.join(part))
}

/// Вложенные папки (без скрытых и системных); нет такой папки — пусто.
pub(super) fn folders(root: &Path, folder: &str) -> Result<Vec<String>> {
    if !root.is_dir() {
        return Err(Error::DeviceGone);
    }
    let Ok(entries) = fs::read_dir(join(root, folder)) else {
        return Ok(Vec::new());
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !imp::hidden(&m)))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with(['.', '$']))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

/// Папка на диске, куда идут книги.
pub(super) struct DirTarget {
    root: PathBuf,
    dir: PathBuf,
}

impl DirTarget {
    pub(super) fn open(root: &Path, folder: &str) -> Result<Self> {
        if !root.is_dir() {
            return Err(Error::DeviceGone);
        }
        let dir = join(root, folder);
        fs::create_dir_all(&dir)?;
        Ok(Self {
            root: root.to_path_buf(),
            dir,
        })
    }

    /// Отключённый диск и нехватка места останавливают отправку, остальное — ошибка файла.
    fn explain(&self, e: Error) -> Error {
        match e {
            Error::Io(_) if !self.root.is_dir() => Error::DeviceGone,
            Error::Io(io) if io.kind() == io::ErrorKind::StorageFull => Error::DeviceFull(0),
            other => other,
        }
    }
}

impl Target for DirTarget {
    fn existing(&mut self) -> Result<Existing> {
        let mut found = Existing::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                found.insert(
                    entry.file_name().to_string_lossy().to_lowercase(),
                    meta.len(),
                );
            }
        }
        Ok(found)
    }

    fn free_space(&mut self) -> Option<u64> {
        space(&self.dir).map(|(free, _)| free)
    }

    /// Пишет во временный файл «.part» и переименовывает: оборванная запись не оставляет
    /// на читалке испорченную книгу.
    fn write(
        &mut self,
        name: &str,
        _size: u64,
        data: &mut dyn Read,
        wrote: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let part = self.dir.join(format!("{name}.part"));
        let result = File::create(&part)
            .map_err(Error::from)
            .and_then(|mut file| {
                pump(
                    data,
                    CHUNK,
                    &mut |bytes| file.write_all(bytes).map_err(Error::from),
                    wrote,
                )?;
                // Читалку могут отключить сразу после «Готово»: данные — на носитель.
                file.sync_all()?;
                Ok(())
            })
            .and_then(|()| Ok(fs::rename(&part, self.dir.join(name))?));
        result.map_err(|e| {
            let _ = fs::remove_file(&part);
            self.explain(e)
        })
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;

    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows::Win32::System::Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE,
    };
    use windows::Win32::System::WindowsProgramming::DRIVE_REMOVABLE;
    use windows::core::HSTRING;

    /// FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM.
    const HIDDEN: u32 = 0x2 | 0x4;

    pub(super) struct Volume {
        pub letter: char,
        pub label: String,
        pub serial: u32,
    }

    pub(super) fn removable() -> Vec<Volume> {
        // Пустой картридер не должен показывать окно «Вставьте диск».
        let mut old = THREAD_ERROR_MODE::default();
        // SAFETY: режим ошибок этого потока, возвращается в конце.
        unsafe {
            let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&raw mut old));
        }
        // SAFETY: без аргументов.
        let mask = unsafe { GetLogicalDrives() };
        let mut found = Vec::new();
        for (i, letter) in ('A'..='Z').enumerate() {
            if mask & (1 << i) == 0 {
                continue;
            }
            let root = HSTRING::from(format!("{letter}:\\"));
            // SAFETY: строки и буферы живут во время вызовов.
            unsafe {
                if GetDriveTypeW(&root) != DRIVE_REMOVABLE {
                    continue;
                }
                let mut label = [0u16; 261];
                let mut serial = 0u32;
                if GetVolumeInformationW(
                    &root,
                    Some(&mut label),
                    Some(&raw mut serial),
                    None,
                    None,
                    None,
                )
                .is_err()
                {
                    continue;
                }
                let len = label.iter().position(|&c| c == 0).unwrap_or(label.len());
                found.push(Volume {
                    letter,
                    label: String::from_utf16_lossy(&label[..len]).trim().to_string(),
                    serial,
                });
            }
        }
        // SAFETY: прежний режим ошибок потока.
        unsafe {
            let _ = SetThreadErrorMode(old, None);
        }
        found
    }

    pub(super) fn space(path: &Path) -> Option<(u64, u64)> {
        let path = HSTRING::from(path.as_os_str());
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: строка и числа живут во время вызова.
        unsafe { GetDiskFreeSpaceExW(&path, Some(&raw mut free), Some(&raw mut total), None) }
            .ok()?;
        Some((free, total))
    }

    pub(super) fn hidden(meta: &std::fs::Metadata) -> bool {
        meta.file_attributes() & HIDDEN != 0
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub(super) struct Volume {
        pub letter: char,
        pub label: String,
        pub serial: u32,
    }

    pub(super) fn removable() -> Vec<Volume> {
        Vec::new()
    }

    pub(super) fn space(_path: &Path) -> Option<(u64, u64)> {
        None
    }

    pub(super) fn hidden(_meta: &std::fs::Metadata) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_folders() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(kind_of(dir.path(), ""), Kind::Drive);
        assert_eq!(kind_of(dir.path(), "PB632"), Kind::PocketBook);
        fs::create_dir_all(dir.path().join("documents")).unwrap();
        fs::create_dir_all(dir.path().join("system")).unwrap();
        assert_eq!(kind_of(dir.path(), ""), Kind::Kindle);
        fs::create_dir_all(dir.path().join(".kobo")).unwrap();
        assert_eq!(kind_of(dir.path(), ""), Kind::Kobo);
    }

    #[test]
    fn lists_visible_folders() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Books", "аудио", ".hidden", "$RECYCLE.BIN", "Books/Новые"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        fs::write(dir.path().join("file.txt"), "x").unwrap();
        assert_eq!(folders(dir.path(), "").unwrap(), ["Books", "аудио"]);
        assert_eq!(folders(dir.path(), "Books").unwrap(), ["Новые"]);
        assert!(folders(dir.path(), "Нет такой").unwrap().is_empty());
        assert!(matches!(
            folders(&dir.path().join("нет"), ""),
            Err(Error::DeviceGone)
        ));
    }
}
