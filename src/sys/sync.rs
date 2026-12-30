use crate::sys::paths::ruta_larga;
use std::ffi::OsStr;
use std::path::Path;

/// Mutex nombrado de Windows para evitar corridas concurrentes de limpieza.
pub struct RunMutex {
    handle: windows_sys::Win32::Foundation::HANDLE,
    acquired: bool,
}

impl RunMutex {
    pub fn try_acquire(name: &str) -> Self {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            if handle.is_null() {
                let _ = GetLastError();
                return Self {
                    handle: std::ptr::null_mut(),
                    acquired: false,
                };
            }
            let wait = WaitForSingleObject(handle, 0);
            let acquired = wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED;
            Self { handle, acquired }
        }
    }

    pub fn is_acquired(&self) -> bool {
        self.acquired
    }
}

impl Drop for RunMutex {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::ReleaseMutex;
        unsafe {
            if !self.handle.is_null() {
                if self.acquired {
                    ReleaseMutex(self.handle);
                }
                CloseHandle(self.handle);
            }
        }
    }
}

/// Comprueba si un mutex nombrado de Windows está tomado actualmente por otro proceso.
pub fn mutex_esta_activo(name: &str) -> bool {
    let m = RunMutex::try_acquire(name);
    !m.is_acquired()
}

/// Evento nombrado de Windows para detener limpiamente un proceso vigilante.
pub struct StopEvent {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl StopEvent {
    pub fn create_reset(name: &str) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent};

        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let handle = CreateEventW(std::ptr::null(), 1, 0, wide.as_ptr());
            if handle.is_null() {
                None
            } else {
                let _ = ResetEvent(handle);
                Some(Self { handle })
            }
        }
    }

    pub fn signal_existing(name: &str) -> bool {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
            if handle.is_null() {
                return false;
            }
            let ok = SetEvent(handle) != 0;
            CloseHandle(handle);
            ok
        }
    }

    pub fn raw_handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.handle
    }
}

impl Drop for StopEvent {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            if !self.handle.is_null() {
                CloseHandle(self.handle);
            }
        }
    }
}

/// Observador nativo Win32 (`FindFirstChangeNotificationW`) de cambios de primer nivel en una carpeta.
pub struct DirWatcher {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

pub enum WatchWait {
    Changed,
    Stopped,
    Timeout,
    Error,
}

impl DirWatcher {
    pub fn new(dir: &Path) -> Result<Self, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        };

        let lp = ruta_larga(dir);
        let wide: Vec<u16> = lp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_SIZE;

        unsafe {
            let handle = FindFirstChangeNotificationW(wide.as_ptr(), 0, flags);
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                Err(format!(
                    "No se pudo observar la carpeta '{}': {}",
                    dir.display(),
                    std::io::Error::last_os_error()
                ))
            } else {
                Ok(Self { handle })
            }
        }
    }

    pub fn wait(&self, stop: Option<&StopEvent>, timeout_ms: u32) -> WatchWait {
        use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification;
        use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, WaitForSingleObject};

        unsafe {
            let wait = if let Some(st) = stop {
                let handles = [st.raw_handle(), self.handle];
                WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms)
            } else {
                WaitForSingleObject(self.handle, timeout_ms)
            };

            if stop.is_some() {
                if wait == WAIT_OBJECT_0 {
                    return WatchWait::Stopped;
                }
                if wait == WAIT_OBJECT_0 + 1 {
                    let _ = FindNextChangeNotification(self.handle);
                    return WatchWait::Changed;
                }
            } else if wait == WAIT_OBJECT_0 {
                let _ = FindNextChangeNotification(self.handle);
                return WatchWait::Changed;
            }

            if wait == WAIT_TIMEOUT {
                WatchWait::Timeout
            } else if wait == WAIT_FAILED {
                WatchWait::Error
            } else {
                WatchWait::Timeout
            }
        }
    }

    pub fn drain_pending(&self) {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        unsafe {
            for _ in 0..16 {
                if WaitForSingleObject(self.handle, 0) == WAIT_OBJECT_0 {
                    let _ = FindNextChangeNotification(self.handle);
                } else {
                    break;
                }
            }
        }
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::FindCloseChangeNotification;
        unsafe {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                let _ = FindCloseChangeNotification(self.handle);
            }
        }
    }
}
