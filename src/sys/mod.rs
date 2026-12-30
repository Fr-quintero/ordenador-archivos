use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CREATE_NO_WINDOW: u32 = 0x08000000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Expande variables de entorno estilo `%USERPROFILE%` en Windows.
pub fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var = &after[..end];
            if let Ok(val) = std::env::var(var) {
                out.push_str(&val);
            } else {
                out.push('%');
                out.push_str(var);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Resuelve la carpeta real de Descargas del usuario (Shell Folders o fallback).
pub fn carpeta_descargas() -> PathBuf {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders")
        {
            if let Ok(val) = hkcu.get_value::<String, _>("{374DE290-123F-4565-9164-39C4925E467B}") {
                let expanded = expand_env_vars(&val);
                let p = PathBuf::from(expanded.trim_end_matches('\\'));
                if p.exists() {
                    return p;
                }
            }
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default"));
    home.join("Downloads")
}

/// Resuelve la carpeta real de Documentos del usuario (Shell Folders o fallback).
pub fn carpeta_documentos() -> PathBuf {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders")
        {
            if let Ok(val) = hkcu.get_value::<String, _>("Personal") {
                let expanded = expand_env_vars(&val);
                let p = PathBuf::from(expanded.trim_end_matches('\\'));
                if p.exists() {
                    return p;
                }
            }
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default"));
    home.join("Documents")
}

/// Agrega el prefijo extendido `\\?\` cuando la ruta supera 240 unidades UTF-16.
/// Resuelve rutas relativas antes de prefijar porque `\\?\` exige rutas absolutas en Windows.
pub fn ruta_larga(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() || p.to_string_lossy().starts_with(r"\\?\") {
        p.to_path_buf()
    } else {
        std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
    };
    let s = abs.to_string_lossy();
    if s.starts_with(r"\\?\") {
        return abs;
    }
    if s.encode_utf16().count() > 240 {
        if let Some(unc) = s.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{}", unc));
        }
        return PathBuf::from(format!(r"\\?\{}", s));
    }
    abs
}

/// Elimina el prefijo `\\?\` o `\\?\UNC\` si está presente.
pub fn sin_prefijo(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{}", unc));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

/// Normaliza un `Path` quitando `\\?\` y barras finales.
pub fn normalizar_raiz(p: &Path) -> PathBuf {
    let clean = sin_prefijo(p);
    let s = clean.to_string_lossy();
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.ends_with(':') {
        PathBuf::from(format!("{}\\", trimmed))
    } else {
        PathBuf::from(trimmed)
    }
}

/// Indica si una entrada es un reparse point (junction, symlink, etc.) en Windows.
pub fn es_reparse_point(path: &Path) -> bool {
    match std::fs::symlink_metadata(ruta_larga(path)) {
        Ok(meta) => (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
        Err(_) => false,
    }
}

/// Quita el atributo de solo lectura antes de eliminar o mover si hace falta.
pub fn quitar_solo_lectura(path: &Path) {
    let lp = ruta_larga(path);
    if let Ok(meta) = std::fs::metadata(&lp) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            // En Windows solo limpia FILE_ATTRIBUTE_READONLY (no aplica modo POSIX).
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&lp, perms);
        }
    }
}

/// Comprueba si un archivo está abierto/bloqueado por otro programa en Windows.
pub fn esta_en_uso(path: &Path) -> bool {
    let lp = ruta_larga(path);
    if let Ok(meta) = std::fs::metadata(&lp) {
        if meta.is_dir() {
            return false;
        }
    }
    match OpenOptions::new().read(true).share_mode(0).open(&lp) {
        Ok(_) => false,
        Err(e) => {
            // ERROR_SHARING_VIOLATION (32) o ERROR_LOCK_VIOLATION (33) o PermissionDenied
            matches!(e.raw_os_error(), Some(32) | Some(33))
                || e.kind() == std::io::ErrorKind::PermissionDenied
        }
    }
}

/// Abre una carpeta o archivo con el Explorador de Windows.
pub fn abrir_en_explorador(path: &Path) -> std::io::Result<()> {
    Command::new("explorer.exe")
        .arg(sin_prefijo(path))
        .spawn()
        .map(|_| ())
}

/// Ejecuta un script corto de PowerShell sin ventana visible pasando variables de entorno.
pub fn run_powershell_hidden_env(script: &str, envs: &[(&str, &str)]) -> Result<String, String> {
    let ps = format!(
        "{}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
    );
    let mut cmd = Command::new(ps);
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-Command",
        script,
    ])
    .creation_flags(CREATE_NO_WINDOW);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("No se pudo ejecutar PowerShell: {}", e))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if err.is_empty() { out } else { err })
    }
}

/// Ejecuta un script corto de PowerShell sin ventana visible y retorna stdout.
pub fn run_powershell_hidden(script: &str) -> Result<String, String> {
    run_powershell_hidden_env(script, &[])
}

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

/// Muestra una notificación Toast de Windows (best-effort) sin interpolar texto en el script.
pub fn notificar_windows(titulo: &str, texto: &str) {
    let script = r#"
try {
    $null = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
    $null = [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
    $t = [Security.SecurityElement]::Escape($env:ORD_TOAST_TITLE)
    $m = [Security.SecurityElement]::Escape($env:ORD_TOAST_MSG)
    $x = New-Object Windows.Data.Xml.Dom.XmlDocument
    $x.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$t</text><text>$m</text></binding></visual></toast>")
    $id = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id).Show([Windows.UI.Notifications.ToastNotification]::new($x))
} catch {}
"#;
    let _ = run_powershell_hidden_env(
        script,
        &[("ORD_TOAST_TITLE", titulo), ("ORD_TOAST_MSG", texto)],
    );
}

#[derive(Debug, Clone)]
pub struct InfoTarea {
    pub existe: bool,
    pub activa: bool,
    pub proxima: Option<String>,
}

pub fn consultar_tarea_programada(nombre: &str) -> InfoTarea {
    let script = r#"
$t = Get-ScheduledTask -TaskName $env:ORD_TASK_NAME -ErrorAction SilentlyContinue
if (-not $t) { 'NO' ; exit 0 }
$i = $t | Get-ScheduledTaskInfo -ErrorAction SilentlyContinue
$act = if ($t.State -ne 'Disabled') { '1' } else { '0' }
$prox = if ($i -and $i.NextRunTime) { $i.NextRunTime.ToString('dd/MM/yyyy HH:mm') } else { '' }
Write-Output "$act|$prox"
"#;
    match run_powershell_hidden_env(script, &[("ORD_TASK_NAME", nombre)]) {
        Ok(out) => {
            if out == "NO" || out.is_empty() {
                InfoTarea {
                    existe: false,
                    activa: false,
                    proxima: None,
                }
            } else {
                let mut parts = out.splitn(2, '|');
                let act = parts.next() == Some("1");
                let prox = parts
                    .next()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                InfoTarea {
                    existe: true,
                    activa: act,
                    proxima: prox,
                }
            }
        }
        Err(_) => InfoTarea {
            existe: false,
            activa: false,
            proxima: None,
        },
    }
}

pub fn registrar_tarea_programada(nombre: &str, exe_path: &Path, hora: &str) -> Result<(), String> {
    let exe_str = sin_prefijo(exe_path).to_string_lossy().to_string();
    let dir_str = sin_prefijo(exe_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .to_string();
    let script = r#"
$acc = New-ScheduledTaskAction -Execute $env:ORD_TASK_EXE -WorkingDirectory $env:ORD_TASK_DIR -Argument '--target descargas --modo auto'
$trg = New-ScheduledTaskTrigger -Weekly -WeeksInterval 1 -DaysOfWeek Monday -At $env:ORD_TASK_TIME
$set = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 2) -MultipleInstances IgnoreNew
$pri = New-ScheduledTaskPrincipal -UserId ("{0}\{1}" -f $env:USERDOMAIN, $env:USERNAME) -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $env:ORD_TASK_NAME -Action $acc -Trigger $trg -Settings $set -Principal $pri -Force -Description 'Ordena la carpeta Descargas cada lunes usando Ordenador de Archivos' | Out-Null
"#;
    run_powershell_hidden_env(
        script,
        &[
            ("ORD_TASK_NAME", nombre),
            ("ORD_TASK_EXE", &exe_str),
            ("ORD_TASK_DIR", &dir_str),
            ("ORD_TASK_TIME", hora),
        ],
    )
    .map(|_| ())
}

pub fn alternar_tarea_programada(nombre: &str, exe_path: &Path) -> Result<bool, String> {
    let info = consultar_tarea_programada(nombre);
    if !info.existe {
        registrar_tarea_programada(nombre, exe_path, "09:00")?;
        Ok(true)
    } else if info.activa {
        run_powershell_hidden_env(
            "Disable-ScheduledTask -TaskName $env:ORD_TASK_NAME | Out-Null",
            &[("ORD_TASK_NAME", nombre)],
        )?;
        Ok(false)
    } else {
        run_powershell_hidden_env(
            "Enable-ScheduledTask -TaskName $env:ORD_TASK_NAME | Out-Null",
            &[("ORD_TASK_NAME", nombre)],
        )?;
        Ok(true)
    }
}

pub fn crear_acceso_directo_escritorio(exe_path: &Path, nombre_lnk: &str) -> Result<PathBuf, String> {
    let exe_str = sin_prefijo(exe_path).to_string_lossy().to_string();
    let dir_str = sin_prefijo(exe_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .to_string();
    let script = r#"
$desk = [Environment]::GetFolderPath('Desktop')
$dest = Join-Path $desk ($env:ORD_LNK_NAME + '.lnk')
$ws = New-Object -ComObject WScript.Shell
$lnk = $ws.CreateShortcut($dest)
$lnk.TargetPath = $env:ORD_LNK_EXE
$lnk.WorkingDirectory = $env:ORD_LNK_DIR
$lnk.IconLocation = ($env:ORD_LNK_EXE + ',0')
$lnk.Description = 'Ordenador unificado de Descargas y Documentos'
$lnk.Save()
Write-Output $dest
"#;
    run_powershell_hidden_env(
        script,
        &[
            ("ORD_LNK_NAME", nombre_lnk),
            ("ORD_LNK_EXE", &exe_str),
            ("ORD_LNK_DIR", &dir_str),
        ],
    )
    .map(PathBuf::from)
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

pub fn registrar_tarea_vigilancia(nombre: &str, exe_path: &Path, root: &Path) -> Result<(), String> {
    let exe_str = sin_prefijo(exe_path).to_string_lossy().to_string();
    let dir_str = sin_prefijo(exe_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .to_string();
    let root_str = sin_prefijo(root).to_string_lossy().to_string();
    let script = r#"
$arg = '--target descargas --modo vigilar --root "' + $env:ORD_WATCH_ROOT + '"'
$acc = New-ScheduledTaskAction -Execute $env:ORD_TASK_EXE -WorkingDirectory $env:ORD_TASK_DIR -Argument $arg
$trg = New-ScheduledTaskTrigger -AtLogOn -User ("{0}\{1}" -f $env:USERDOMAIN, $env:USERNAME)
$set = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Days 365) -MultipleInstances IgnoreNew
$pri = New-ScheduledTaskPrincipal -UserId ("{0}\{1}" -f $env:USERDOMAIN, $env:USERNAME) -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $env:ORD_TASK_NAME -Action $acc -Trigger $trg -Settings $set -Principal $pri -Force -Description 'Vigila Descargas en tiempo real para ordenar archivos nuevos automaticamente' | Out-Null
"#;
    run_powershell_hidden_env(
        script,
        &[
            ("ORD_TASK_NAME", nombre),
            ("ORD_TASK_EXE", &exe_str),
            ("ORD_TASK_DIR", &dir_str),
            ("ORD_WATCH_ROOT", &root_str),
        ],
    )
    .map(|_| ())
}

pub fn deshabilitar_tarea(nombre: &str) -> Result<(), String> {
    run_powershell_hidden_env(
        "if (Get-ScheduledTask -TaskName $env:ORD_TASK_NAME -ErrorAction SilentlyContinue) { Disable-ScheduledTask -TaskName $env:ORD_TASK_NAME | Out-Null }",
        &[("ORD_TASK_NAME", nombre)],
    )
    .map(|_| ())
}

pub fn lanzar_vigilante_background(exe_path: &Path, root: &Path) -> Result<(), String> {
    Command::new(sin_prefijo(exe_path))
        .args(["--target", "descargas", "--modo", "vigilar", "--root"])
        .arg(sin_prefijo(root))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("No se pudo iniciar el vigilante en segundo plano: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ruta_larga_y_sin_prefijo() {
        let rel = Path::new("carpeta_corta");
        let lr = ruta_larga(rel);
        assert!(lr.is_absolute());

        let larga = PathBuf::from(format!(r"C:\{}\archivo.txt", "a".repeat(250)));
        let pref = ruta_larga(&larga);
        assert!(pref.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(sin_prefijo(&pref), larga);
    }
}
