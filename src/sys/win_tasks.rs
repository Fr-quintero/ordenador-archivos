use crate::sys::paths::sin_prefijo;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CREATE_NO_WINDOW: u32 = 0x08000000;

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
$acc = New-ScheduledTaskAction -Execute $env:ORD_TASK_EXE -WorkingDirectory $env:ORD_TASK_DIR -Argument '--target descargas --modo ordenar --si --notificar'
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

pub fn registrar_tarea_vigilancia(nombre: &str, exe_path: &Path, root: &Path) -> Result<(), String> {
    let exe_str = sin_prefijo(exe_path).to_string_lossy().to_string();
    let dir_str = sin_prefijo(exe_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .to_string();
    let root_str = sin_prefijo(root).to_string_lossy().to_string();
    let script = r#"
$arg = '--target descargas --modo vigilar --si --root "' + $env:ORD_WATCH_ROOT + '"'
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
        .args(["--target", "descargas", "--modo", "vigilar", "--si", "--root"])
        .arg(sin_prefijo(root))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("No se pudo iniciar el vigilante en segundo plano: {}", e))
}
