//! Устройства MTP через Windows Portable Devices (WPD): телефоны и планшеты Android, новые Kindle.
//!
//! Каждый вызов идёт в своём потоке с COM (MTA, `in_mta`): объекты WPD его не покидают.
//! Имена файлов на телефоне сравниваются без учёта регистра, как в его памяти.

use std::collections::HashMap;
use std::io::Read;
use std::ptr;

use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceContent, IPortableDeviceKeyCollection, IPortableDeviceManager,
    IPortableDevicePropVariantCollection, IPortableDeviceProperties, IPortableDeviceValues,
    PORTABLE_DEVICE_DELETE_NO_RECURSION, PortableDeviceFTM, PortableDeviceKeyCollection,
    PortableDeviceManager, PortableDevicePropVariantCollection, PortableDeviceValues,
    WPD_CLIENT_MAJOR_VERSION, WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME, WPD_CLIENT_REVISION,
    WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, WPD_CONTENT_TYPE_FOLDER, WPD_CONTENT_TYPE_GENERIC_FILE,
    WPD_DEVICE_OBJECT_ID, WPD_DEVICE_PROTOCOL, WPD_FUNCTIONAL_CATEGORY_STORAGE,
    WPD_FUNCTIONAL_OBJECT_CATEGORY, WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_FORMAT,
    WPD_OBJECT_FORMAT_PROPERTIES_ONLY, WPD_OBJECT_FORMAT_UNSPECIFIED, WPD_OBJECT_NAME,
    WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_PARENT_ID, WPD_OBJECT_PERSISTENT_UNIQUE_ID,
    WPD_OBJECT_SIZE, WPD_STORAGE_CAPACITY, WPD_STORAGE_DESCRIPTION,
    WPD_STORAGE_FREE_SPACE_IN_BYTES,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IStream, STGC_DEFAULT,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::core::{GUID, HSTRING, Interface, PWSTR, w};

use super::send::{Existing, Target, pump};
use super::{Device, Kind, Location, Storage};
use crate::error::{Error, Result};

/// Уровень олицетворения клиента WPD (SECURITY_IMPERSONATION из winnt.h).
const SECURITY_IMPERSONATION: u32 = 2 << 16;
/// Кусок записи — не меньше и не больше этого, сколько бы ни советовало устройство.
const MIN_CHUNK: usize = 64 * 1024;
const MAX_CHUNK: usize = 1024 * 1024;

type WinResult<T> = windows::core::Result<T>;

/// Ошибка WPD: отключённое устройство и нехватка места — отдельно (они останавливают отправку).
fn device_error(e: windows::core::Error) -> Error {
    const GONE: [u32; 4] = [
        0x8007_048F, // ERROR_DEVICE_NOT_CONNECTED
        0x8007_0015, // ERROR_NOT_READY
        0x8007_01B1, // ERROR_NO_SUCH_DEVICE
        0x802A_0002, // E_WPD_DEVICE_NOT_OPEN
    ];
    const FULL: [u32; 2] = [
        0x8007_0070, // ERROR_DISK_FULL
        0x8007_0027, // ERROR_HANDLE_DISK_FULL
    ];
    let code = e.code().0 as u32;
    if GONE.contains(&code) {
        Error::DeviceGone
    } else if FULL.contains(&code) {
        Error::DeviceFull(0)
    } else {
        Error::Device(format!("{code:#010X} {}", e.message()))
    }
}

trait Wpd<T> {
    fn wpd(self) -> Result<T>;
}

impl<T> Wpd<T> for WinResult<T> {
    fn wpd(self) -> Result<T> {
        self.map_err(device_error)
    }
}

/// Выполняет `work` в новом потоке с COM (MTA).
fn in_mta<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("mtp".into())
            .spawn_scoped(scope, || {
                // SAFETY: COM этого потока; CoUninitialize — когда объекты COM из work уже
                // освобождены (work их не возвращает: T — данные).
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                    .ok()
                    .wpd()?;
                let result = work();
                unsafe { CoUninitialize() };
                result
            })?;
        worker
            .join()
            .unwrap_or_else(|_| Err(Error::Other("mtp: panic".into())))
    })
}

fn create<T: Interface>(class: &GUID) -> WinResult<T> {
    // SAFETY: вызывается только внутри in_mta.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }
}

/// Строка, выделенная WPD: копируется, память освобождается.
fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: строка WPD с нулём в конце, выделена CoTaskMemAlloc и больше не используется.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn string(values: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: ключ — константа WPD.
    unsafe { values.GetStringValue(key) }
        .ok()
        .map(take)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn guid(values: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<GUID> {
    // SAFETY: ключ — константа WPD.
    unsafe { values.GetGuidValue(key) }.ok()
}

fn number(values: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<u64> {
    // SAFETY: ключ — константа WPD.
    unsafe { values.GetUnsignedLargeIntegerValue(key) }.ok()
}

fn keys(list: &[PROPERTYKEY]) -> WinResult<IPortableDeviceKeyCollection> {
    let keys: IPortableDeviceKeyCollection = create(&PortableDeviceKeyCollection)?;
    for key in list {
        // SAFETY: ключ живёт во время вызова (коллекция копирует его).
        unsafe { keys.Add(key) }?;
    }
    Ok(keys)
}

/// Строка устройства у диспетчера WPD (имя, описание, производитель): сначала длина, потом строка.
fn manager_string(get: impl Fn(PWSTR, *mut u32) -> WinResult<()>) -> String {
    let mut len = 0u32;
    let _ = get(PWSTR::null(), &raw mut len);
    if len == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize];
    if get(PWSTR(buf.as_mut_ptr()), &raw mut len).is_err() {
        return String::new();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Подключённые устройства WPD (их id PnP).
fn device_ids(manager: &IPortableDeviceManager) -> WinResult<Vec<String>> {
    // SAFETY: буфер на count строк; строки освобождает take.
    unsafe {
        let _ = manager.RefreshDeviceList();
        let mut count = 0u32;
        manager.GetDevices(ptr::null_mut(), &raw mut count)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut ids = vec![PWSTR::null(); count as usize];
        manager.GetDevices(ids.as_mut_ptr(), &raw mut count)?;
        Ok(ids.into_iter().take(count as usize).map(take).collect())
    }
}

/// Название и вид устройства по сведениям диспетчера (устройство не открывается).
fn identify(manager: &IPortableDeviceManager, pnp: &str) -> (String, Kind) {
    let id = HSTRING::from(pnp);
    // SAFETY: строка id и буферы живут во время вызовов.
    let (name, description, maker) = unsafe {
        (
            manager_string(|buf, len| manager.GetDeviceFriendlyName(&id, buf, len)),
            manager_string(|buf, len| manager.GetDeviceDescription(&id, buf, len)),
            manager_string(|buf, len| manager.GetDeviceManufacturer(&id, buf, len)),
        )
    };
    let kind = Kind::guess(&format!("{maker} {name} {description}")).unwrap_or(Kind::Phone);
    let name = [name, description, maker]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "MTP".into());
    (name, kind)
}

fn open(pnp: &str) -> WinResult<IPortableDevice> {
    let client: IPortableDeviceValues = create(&PortableDeviceValues)?;
    // SAFETY: ключи — константы WPD, строки живут во время вызовов.
    unsafe {
        client.SetStringValue(&WPD_CLIENT_NAME, w!("BurmaReader"))?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
        client.SetUnsignedIntegerValue(
            &WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE,
            SECURITY_IMPERSONATION,
        )?;
        let device: IPortableDevice = create(&PortableDeviceFTM)?;
        device.Open(&HSTRING::from(pnp), &client)?;
        Ok(device)
    }
}

/// Открытое устройство: закрывается при выходе из области.
struct Opened {
    device: IPortableDevice,
    content: IPortableDeviceContent,
    properties: IPortableDeviceProperties,
}

impl Opened {
    fn new(pnp: &str) -> WinResult<Self> {
        let device = open(pnp)?;
        // SAFETY: устройство открыто.
        let content = unsafe { device.Content() }?;
        let properties = unsafe { content.Properties() }?;
        Ok(Self {
            device,
            content,
            properties,
        })
    }

    /// Дочерние объекты `parent`.
    fn children(&self, parent: &str) -> WinResult<Vec<String>> {
        let parent = HSTRING::from(parent);
        // SAFETY: строки живут во время вызовов; id освобождает take.
        unsafe {
            let list = self.content.EnumObjects(0, &parent, None)?;
            let mut found = Vec::new();
            loop {
                let mut batch = [PWSTR::null(); 64];
                let mut fetched = 0u32;
                let hr = list.Next(&mut batch, &raw mut fetched);
                let fetched = (fetched as usize).min(batch.len());
                found.extend(batch[..fetched].iter().map(|p| take(*p)));
                hr.ok()?;
                if fetched < batch.len() {
                    break;
                }
            }
            Ok(found)
        }
    }

    fn values(
        &self,
        object: &str,
        keys: &IPortableDeviceKeyCollection,
    ) -> WinResult<IPortableDeviceValues> {
        // SAFETY: строка живёт во время вызова.
        unsafe { self.properties.GetValues(&HSTRING::from(object), keys) }
    }

    /// Диск (MSC), который Windows показывает и как устройство WPD: он уже есть среди дисков.
    fn is_drive(&self) -> bool {
        let Ok(keys) = keys(&[WPD_DEVICE_PROTOCOL]) else {
            return false;
        };
        // SAFETY: WPD_DEVICE_OBJECT_ID — константа WPD.
        let values = unsafe { self.properties.GetValues(WPD_DEVICE_OBJECT_ID, &keys) };
        values
            .ok()
            .and_then(|v| string(&v, &WPD_DEVICE_PROTOCOL))
            .is_some_and(|p| p.to_ascii_uppercase().starts_with("MSC"))
    }

    /// Хранилища: память телефона, карта (пусто у заблокированного телефона).
    fn storages(&self) -> WinResult<Vec<(String, Storage)>> {
        let keys = keys(&[
            WPD_FUNCTIONAL_OBJECT_CATEGORY,
            WPD_OBJECT_PERSISTENT_UNIQUE_ID,
            WPD_OBJECT_NAME,
            WPD_STORAGE_DESCRIPTION,
            WPD_STORAGE_FREE_SPACE_IN_BYTES,
            WPD_STORAGE_CAPACITY,
        ])?;
        let mut found = Vec::new();
        for object in self.children("DEVICE")? {
            let Ok(v) = self.values(&object, &keys) else {
                continue;
            };
            if guid(&v, &WPD_FUNCTIONAL_OBJECT_CATEGORY) != Some(WPD_FUNCTIONAL_CATEGORY_STORAGE) {
                continue;
            }
            let storage = Storage {
                id: string(&v, &WPD_OBJECT_PERSISTENT_UNIQUE_ID).unwrap_or_else(|| object.clone()),
                name: string(&v, &WPD_OBJECT_NAME)
                    .or_else(|| string(&v, &WPD_STORAGE_DESCRIPTION))
                    .unwrap_or_default(),
                free: number(&v, &WPD_STORAGE_FREE_SPACE_IN_BYTES),
                capacity: number(&v, &WPD_STORAGE_CAPACITY),
            };
            found.push((object, storage));
        }
        Ok(found)
    }

    /// Хранилище по id (пустой id — первое).
    fn storage(&self, id: &str) -> Result<(String, Storage)> {
        let storages = self.storages().wpd()?;
        if storages.is_empty() {
            return Err(Error::DeviceLocked);
        }
        storages
            .into_iter()
            .find(|(_, s)| id.is_empty() || s.id == id)
            .ok_or(Error::DeviceGone)
    }

    /// Файлы и папки в `parent`.
    fn entries(&self, parent: &str) -> WinResult<Vec<Entry>> {
        let keys = keys(&[
            WPD_OBJECT_CONTENT_TYPE,
            WPD_OBJECT_ORIGINAL_FILE_NAME,
            WPD_OBJECT_NAME,
            WPD_OBJECT_SIZE,
        ])?;
        let mut found = Vec::new();
        for object in self.children(parent)? {
            let Ok(v) = self.values(&object, &keys) else {
                continue;
            };
            let Some(name) =
                string(&v, &WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| string(&v, &WPD_OBJECT_NAME))
            else {
                continue;
            };
            found.push(Entry {
                folder: guid(&v, &WPD_OBJECT_CONTENT_TYPE) == Some(WPD_CONTENT_TYPE_FOLDER),
                size: number(&v, &WPD_OBJECT_SIZE).unwrap_or(0),
                object,
                name,
            });
        }
        Ok(found)
    }

    /// Папка по пути от хранилища; `create` — создать недостающие (иначе нет папки — None).
    fn folder(&self, storage: &str, path: &str, create: bool) -> WinResult<Option<String>> {
        let mut current = storage.to_string();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let lower = part.to_lowercase();
            let found = self
                .entries(&current)?
                .into_iter()
                .find(|e| e.folder && e.name.to_lowercase() == lower);
            current = match found {
                Some(e) => e.object,
                None if create => self.create_folder(&current, part)?,
                None => return Ok(None),
            };
        }
        Ok(Some(current))
    }

    fn create_folder(&self, parent: &str, name: &str) -> WinResult<String> {
        let values: IPortableDeviceValues = create(&PortableDeviceValues)?;
        let name = HSTRING::from(name);
        // SAFETY: ключи — константы WPD, строки живут во время вызовов; id освобождает take.
        unsafe {
            values.SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent))?;
            values.SetStringValue(&WPD_OBJECT_NAME, &name)?;
            values.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &name)?;
            values.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FOLDER)?;
            values.SetGuidValue(&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_PROPERTIES_ONLY)?;
            let mut id = PWSTR::null();
            self.content
                .CreateObjectWithPropertiesOnly(&values, &raw mut id)?;
            Ok(take(id))
        }
    }

    fn delete(&self, object: &str) -> WinResult<()> {
        let ids: IPortableDevicePropVariantCollection =
            create(&PortableDevicePropVariantCollection)?;
        let mut wide: Vec<u16> = object.encode_utf16().chain([0]).collect();
        let mut value = PROPVARIANT::default();
        // SAFETY: строка живёт до конца функции; Add копирует значение (PropVariantCopy), так что
        // коллекция не держит указатель на неё.
        unsafe {
            let inner = &mut value.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = PWSTR(wide.as_mut_ptr());
            ids.Add(&value)?;
            self.content.Delete(
                PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
                &ids,
                ptr::null_mut(),
            )
        }
    }

    /// Новый файл в `parent`: размер известен заранее, данные — кусками в поток устройства.
    fn create_file(
        &self,
        parent: &str,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        wrote: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let values: IPortableDeviceValues = create(&PortableDeviceValues).wpd()?;
        let name = HSTRING::from(name);
        let mut stream: Option<IStream> = None;
        let mut optimal = 0u32;
        // SAFETY: ключи — константы WPD, строки живут во время вызовов.
        unsafe {
            values
                .SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent))
                .wpd()?;
            values
                .SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &name)
                .wpd()?;
            values.SetStringValue(&WPD_OBJECT_NAME, &name).wpd()?;
            values
                .SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size)
                .wpd()?;
            values
                .SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_GENERIC_FILE)
                .wpd()?;
            values
                .SetGuidValue(&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_UNSPECIFIED)
                .wpd()?;
            self.content
                .CreateObjectWithPropertiesAndData(
                    &values,
                    &raw mut stream,
                    &raw mut optimal,
                    ptr::null_mut(),
                )
                .wpd()?;
        }
        let stream = stream.ok_or_else(|| Error::Device("no data stream".into()))?;
        let chunk = (optimal as usize).clamp(MIN_CHUNK, MAX_CHUNK);
        let sent = pump(data, chunk, &mut |bytes| write_all(&stream, bytes), wrote);
        match sent {
            // SAFETY: поток устройства; после Commit файл появляется на устройстве.
            Ok(_) => unsafe { stream.Commit(STGC_DEFAULT) }.wpd(),
            Err(e) => {
                // Отмена или ошибка: файл на устройстве не создаётся.
                let _ = unsafe { stream.Revert() };
                Err(e)
            }
        }
    }

    /// Устройство отвечает (после ошибки записи: не отключили ли его).
    fn alive(&self, object: &str) -> bool {
        keys(&[WPD_OBJECT_NAME]).is_ok_and(|k| self.values(object, &k).is_ok())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: устройство открыто в этом потоке.
        let _ = unsafe { self.device.Close() };
    }
}

struct Entry {
    object: String,
    name: String,
    folder: bool,
    size: u64,
}

fn write_all(stream: &IStream, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        let mut written = 0u32;
        let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        // SAFETY: буфер живёт во время вызова, len — не больше его длины.
        unsafe { stream.Write(bytes.as_ptr().cast(), len, Some(&raw mut written)) }
            .ok()
            .wpd()?;
        if written == 0 {
            return Err(Error::Device("the device accepted no data".into()));
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

/// Устройства MTP (кроме дисков: они в drive.rs).
pub(super) fn list() -> Vec<Device> {
    in_mta(|| {
        let manager: IPortableDeviceManager = create(&PortableDeviceManager).wpd()?;
        let mut devices = Vec::new();
        for pnp in device_ids(&manager).wpd()? {
            let (name, kind) = identify(&manager, &pnp);
            // Не открылось или нет хранилищ — телефон заблокирован или занят.
            let storages = match Opened::new(&pnp) {
                Ok(opened) if opened.is_drive() => continue,
                Ok(opened) => opened
                    .storages()
                    .map(|s| s.into_iter().map(|(_, s)| s).collect())
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            devices.push(Device {
                id: format!("mtp:{pnp}"),
                name,
                drive: None,
                kind,
                storages,
                storage: String::new(),
                folder: String::new(),
                location: Location::Mtp(pnp),
            });
        }
        Ok(devices)
    })
    .unwrap_or_default()
}

/// Подключённое устройство по id PnP — без хранилищ (их откроет отправка).
pub(super) fn describe(pnp: &str) -> Result<Device> {
    in_mta(|| {
        let manager: IPortableDeviceManager = create(&PortableDeviceManager).wpd()?;
        if !device_ids(&manager)
            .wpd()?
            .iter()
            .any(|id| id.eq_ignore_ascii_case(pnp))
        {
            return Err(Error::DeviceGone);
        }
        let (name, kind) = identify(&manager, pnp);
        Ok(Device {
            id: format!("mtp:{pnp}"),
            name,
            drive: None,
            kind,
            storages: Vec::new(),
            storage: String::new(),
            folder: String::new(),
            location: Location::Mtp(pnp.to_string()),
        })
    })
}

/// Вложенные папки `path` в хранилище; нет такой папки — пусто.
pub(super) fn folders(pnp: &str, storage: &str, path: &str) -> Result<Vec<String>> {
    in_mta(|| {
        let opened = Opened::new(pnp).wpd()?;
        let (object, _) = opened.storage(storage)?;
        let Some(folder) = opened.folder(&object, path, false).wpd()? else {
            return Ok(Vec::new());
        };
        let mut names: Vec<String> = opened
            .entries(&folder)
            .wpd()?
            .into_iter()
            .filter(|e| e.folder && !e.name.starts_with('.'))
            .map(|e| e.name)
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        Ok(names)
    })
}

/// Папка на устройстве, куда идут книги.
struct MtpTarget<'a> {
    opened: &'a Opened,
    folder: String,
    /// Файлы папки: имя в нижнем регистре → (объект, размер).
    files: HashMap<String, (String, u64)>,
    free: Option<u64>,
}

impl Target for MtpTarget<'_> {
    fn existing(&mut self) -> Result<Existing> {
        Ok(self
            .files
            .iter()
            .map(|(name, (_, size))| (name.clone(), *size))
            .collect())
    }

    fn free_space(&mut self) -> Option<u64> {
        self.free
    }

    /// Прежний файл с тем же именем удаляется: MTP не умеет переписывать файлы.
    fn write(
        &mut self,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        wrote: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let mut result = Ok(());
        if let Some((object, _)) = self.files.remove(&name.to_lowercase()) {
            result = self.opened.delete(&object).wpd();
        }
        if result.is_ok() {
            result = self
                .opened
                .create_file(&self.folder, name, size, data, wrote);
        }
        match result {
            Err(e) if !matches!(e, Error::Cancelled) && !self.opened.alive(&self.folder) => {
                Err(Error::DeviceGone)
            }
            other => other,
        }
    }
}

/// Отправка в папку `folder` хранилища `storage`: `work` пишет файлы через Target.
pub(super) fn send<T: Send>(
    pnp: &str,
    storage: &str,
    folder: &str,
    work: impl FnOnce(&mut dyn Target) -> Result<T> + Send,
) -> Result<T> {
    in_mta(|| {
        let opened = Opened::new(pnp).wpd()?;
        let (object, info) = opened.storage(storage)?;
        let folder = opened
            .folder(&object, folder, true)
            .wpd()?
            .ok_or(Error::DeviceGone)?;
        let files = opened
            .entries(&folder)
            .wpd()?
            .into_iter()
            .filter(|e| !e.folder)
            .map(|e| (e.name.to_lowercase(), (e.object, e.size)))
            .collect();
        let mut target = MtpTarget {
            opened: &opened,
            folder,
            files,
            free: info.free,
        };
        work(&mut target)
    })
}
