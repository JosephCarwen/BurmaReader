//! Подключение и отключение устройств: уведомления Windows (CM_Register_Notification) об
//! интерфейсах WPD (телефоны) и томах (диски). Интерфейсу — событие devices-changed после паузы:
//! букву диску Windows даёт не сразу, а одно устройство приходит несколькими интерфейсами.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use tauri::{AppHandle, Emitter};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::Win32::Devices::PortableDevices::GUID_DEVINTERFACE_WPD;
use windows::Win32::System::Ioctl::GUID_DEVINTERFACE_VOLUME;

use super::EVENT_DEVICES_CHANGED;

/// Событие уходит, когда уведомлений не было столько времени.
const QUIET: Duration = Duration::from_millis(700);

static CHANGES: OnceLock<Sender<()>> = OnceLock::new();

/// Начинает слежение (до конца работы программы: уведомления не снимаются).
pub(super) fn start(app: AppHandle) {
    let (tx, rx) = mpsc::channel::<()>();
    if CHANGES.set(tx).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("devices-watch".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                while rx.recv_timeout(QUIET).is_ok() {}
                let _ = app.emit(EVENT_DEVICES_CHANGED, ());
            }
        });
    if spawned.is_err() {
        return;
    }
    for class in [GUID_DEVINTERFACE_WPD, GUID_DEVINTERFACE_VOLUME] {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = class;
        let mut handle = HCMNOTIFICATION::default();
        // SAFETY: фильтр живёт во время вызова, обработчик — функция программы; уведомление
        // не снимается, поэтому handle не освобождается.
        let result =
            unsafe { CM_Register_Notification(&filter, None, Some(on_change), &raw mut handle) };
        if result != CR_SUCCESS {
            eprintln!("devices: CM_Register_Notification {}", result.0);
        }
    }
}

/// Вызывается Windows в потоке пула: только отметка, работа — в потоке devices-watch.
unsafe extern "system" fn on_change(
    _notify: HCMNOTIFICATION,
    _context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    if (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
        || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
        && let Some(tx) = CHANGES.get()
    {
        let _ = tx.send(());
    }
    0
}
