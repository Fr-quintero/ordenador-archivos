use crate::sys::carpeta_windows;
use crate::sys::paths::sin_prefijo;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Ejecuta un script corto de PowerShell sin ventana visible pasando variables de entorno.
pub fn run_powershell_hidden_env(script: &str, envs: &[(&str, &str)]) -> Result<String, String> {
    let ps = carpeta_windows().join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = Command::new(ps);
    cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", script])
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

fn schtasks_exe() -> PathBuf {
    carpeta_windows().join(r"System32\schtasks.exe")
}

fn run_schtasks(args: &[&str]) -> Result<String, String> {
    let output = Command::new(schtasks_exe())
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("No se pudo ejecutar schtasks.exe: {}", e))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if err.is_empty() { out } else { err })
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoTarea {
    pub existe: bool,
    pub activa: bool,
    pub proxima: Option<String>,
}

/// Parsea la salida CSV sin cabecera de `schtasks /Query /TN <nombre> /FO CSV /NH`.
pub fn parsear_csv_schtasks(csv_text: &str) -> InfoTarea {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(csv_text.as_bytes());
    for rec in rdr.records().flatten() {
        if rec.len() >= 3 {
            let next_raw = rec.get(1).unwrap_or("").trim();
            let status_raw = rec.get(2).unwrap_or("").trim().to_ascii_lowercase();
            let proxima = if next_raw.is_empty()
                || next_raw.eq_ignore_ascii_case("N/A")
                || next_raw.eq_ignore_ascii_case("Nunca")
                || next_raw.eq_ignore_ascii_case("Never")
            {
                None
            } else {
                Some(next_raw.to_string())
            };
            let deshabilitada =
                status_raw.starts_with("disabl") || status_raw.starts_with("deshabilit");
            return InfoTarea {
                existe: true,
                activa: !deshabilitada,
                proxima,
            };
        }
    }
    InfoTarea {
        existe: false,
        activa: false,
        proxima: None,
    }
}

pub fn consultar_tarea_programada(nombre: &str) -> InfoTarea {
    match run_schtasks(&["/Query", "/TN", nombre, "/FO", "CSV", "/NH"]) {
        Ok(out) if !out.is_empty() => parsear_csv_schtasks(&out),
        _ => InfoTarea {
            existe: false,
            activa: false,
            proxima: None,
        },
    }
}

/// Valida que una ruta no contenga comillas ni caracteres de control antes de citarla en `/TR`.
fn validar_ruta_para_tarea(path: &Path, etiqueta: &str) -> Result<String, String> {
    let s = sin_prefijo(path).to_string_lossy().to_string();
    if s.is_empty() || s.contains('"') || s.chars().any(|c| c.is_control()) {
        return Err(format!(
            "Ruta inválida para tarea programada ({}): {}",
            etiqueta, s
        ));
    }
    Ok(s)
}

/// Construye la línea `/TR` debidamente citada para `schtasks /Create` de la tarea semanal.
pub fn construir_tr_tarea_descargas(exe_path: &Path) -> Result<String, String> {
    let exe_str = validar_ruta_para_tarea(exe_path, "exe")?;
    Ok(format!(
        "\"{}\" --target descargas --modo ordenar --si --notificar",
        exe_str
    ))
}

fn escapar_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Construye el XML UTF-16 del Programador de Tareas para vigilancia al iniciar sesión sin requerir admin.
pub fn construir_xml_tarea_vigilancia(
    exe_path: &Path,
    root: &Path,
    user_id: &str,
) -> Result<String, String> {
    let exe_str = validar_ruta_para_tarea(exe_path, "exe")?;
    let dir_str = sin_prefijo(exe_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .to_string();
    let root_str = validar_ruta_para_tarea(root, "root")?;
    let args = format!(
        "--target descargas --modo vigilar --si --root \"{}\"",
        root_str
    );

    Ok(format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n",
            "<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n",
            "  <RegistrationInfo>\r\n",
            "    <Description>Vigila Descargas en tiempo real para ordenar archivos nuevos automaticamente</Description>\r\n",
            "  </RegistrationInfo>\r\n",
            "  <Triggers>\r\n",
            "    <LogonTrigger>\r\n",
            "      <Enabled>true</Enabled>\r\n",
            "      <UserId>{user}</UserId>\r\n",
            "    </LogonTrigger>\r\n",
            "  </Triggers>\r\n",
            "  <Principals>\r\n",
            "    <Principal id=\"Author\">\r\n",
            "      <UserId>{user}</UserId>\r\n",
            "      <LogonType>InteractiveToken</LogonType>\r\n",
            "      <RunLevel>LeastPrivilege</RunLevel>\r\n",
            "    </Principal>\r\n",
            "  </Principals>\r\n",
            "  <Settings>\r\n",
            "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n",
            "    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n",
            "    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n",
            "    <StartWhenAvailable>true</StartWhenAvailable>\r\n",
            "    <ExecutionTimeLimit>P365D</ExecutionTimeLimit>\r\n",
            "    <Enabled>true</Enabled>\r\n",
            "  </Settings>\r\n",
            "  <Actions Context=\"Author\">\r\n",
            "    <Exec>\r\n",
            "      <Command>{exe}</Command>\r\n",
            "      <Arguments>{args}</Arguments>\r\n",
            "      <WorkingDirectory>{dir}</WorkingDirectory>\r\n",
            "    </Exec>\r\n",
            "  </Actions>\r\n",
            "</Task>\r\n"
        ),
        user = escapar_xml(user_id),
        exe = escapar_xml(&exe_str),
        args = escapar_xml(&args),
        dir = escapar_xml(&dir_str),
    ))
}

pub fn registrar_tarea_programada(nombre: &str, exe_path: &Path, hora: &str) -> Result<(), String> {
    let tr = construir_tr_tarea_descargas(exe_path)?;
    run_schtasks(&[
        "/Create", "/TN", nombre, "/TR", &tr, "/SC", "WEEKLY", "/D", "MON", "/ST", hora, "/F",
    ])
    .map(|_| ())
}

pub fn alternar_tarea_programada(nombre: &str, exe_path: &Path) -> Result<bool, String> {
    let info = consultar_tarea_programada(nombre);
    if !info.existe {
        registrar_tarea_programada(nombre, exe_path, "09:00")?;
        Ok(true)
    } else if info.activa {
        run_schtasks(&["/Change", "/TN", nombre, "/DISABLE"])?;
        Ok(false)
    } else {
        run_schtasks(&["/Change", "/TN", nombre, "/ENABLE"])?;
        Ok(true)
    }
}

pub fn crear_acceso_directo_escritorio(
    exe_path: &Path,
    nombre_lnk: &str,
) -> Result<PathBuf, String> {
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

pub fn registrar_tarea_vigilancia(
    nombre: &str,
    exe_path: &Path,
    root: &Path,
) -> Result<(), String> {
    let user = std::env::var("USERNAME").map_err(|_| "USERNAME no disponible".to_string())?;
    let user_id = match std::env::var("USERDOMAIN") {
        Ok(dom) if !dom.is_empty() => format!("{}\\{}", dom, user),
        _ => user,
    };
    let xml = construir_xml_tarea_vigilancia(exe_path, root, &user_id)?;

    let mut tmp = std::env::temp_dir();
    let pid = std::process::id();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    tmp.push(format!("ordenador_task_{}_{}.xml", pid, ts));

    let mut utf16_bytes: Vec<u8> = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&u.to_le_bytes());
    }
    fs::write(&tmp, utf16_bytes)
        .map_err(|e| format!("No se pudo escribir XML temporal de tarea: {}", e))?;

    let tmp_str = tmp.to_string_lossy().to_string();
    let res = run_schtasks(&["/Create", "/TN", nombre, "/XML", &tmp_str, "/F"]);
    let _ = fs::remove_file(&tmp);
    res.map(|_| ())
}

pub fn deshabilitar_tarea(nombre: &str) -> Result<(), String> {
    if consultar_tarea_programada(nombre).existe {
        run_schtasks(&["/Change", "/TN", nombre, "/DISABLE"]).map(|_| ())?;
    }
    Ok(())
}

pub fn lanzar_vigilante_background(exe_path: &Path, root: &Path) -> Result<(), String> {
    Command::new(sin_prefijo(exe_path))
        .args([
            "--target",
            "descargas",
            "--modo",
            "vigilar",
            "--si",
            "--root",
        ])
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
    fn test_construir_tr_tarea_descargas_cita_espacios_y_rechaza_comillas() {
        let exe = Path::new(r"C:\Mi Carpeta\ordenador-archivos.exe");
        let tr = construir_tr_tarea_descargas(exe).unwrap();
        assert_eq!(
            tr,
            "\"C:\\Mi Carpeta\\ordenador-archivos.exe\" --target descargas --modo ordenar --si --notificar"
        );

        let mal = Path::new("C:\\Bad\"Path\\ordenador.exe");
        assert!(construir_tr_tarea_descargas(mal).is_err());
    }

    #[test]
    fn test_construir_xml_tarea_vigilancia_escapa_caracteres() {
        let exe = Path::new(r"C:\App & Test\ordenador-archivos.exe");
        let root = Path::new(r"C:\Users\User & Co\Downloads");
        let xml = construir_xml_tarea_vigilancia(exe, root, "DOM\\user").unwrap();
        assert!(xml.contains("C:\\App &amp; Test\\ordenador-archivos.exe"));
        assert!(xml.contains("--root &quot;C:\\Users\\User &amp; Co\\Downloads&quot;"));
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
    }

    #[test]
    fn test_parsear_csv_schtasks_es_y_en() {
        let es_listo = "\"\\Ordenar Descargas\",\"04/01/2027 09:00:00 a. m.\",\"Listo\"";
        let info = parsear_csv_schtasks(es_listo);
        assert_eq!(
            info,
            InfoTarea {
                existe: true,
                activa: true,
                proxima: Some("04/01/2027 09:00:00 a. m.".into()),
            }
        );

        let es_deshab = "\"\\Ordenar Descargas\",\"N/A\",\"Deshabilitado\"";
        assert_eq!(
            parsear_csv_schtasks(es_deshab),
            InfoTarea {
                existe: true,
                activa: false,
                proxima: None,
            }
        );

        let en_dis = "\"\\Ordenar Descargas\",\"01/04/2027 09:00:00\",\"Disabled\"";
        assert_eq!(
            parsear_csv_schtasks(en_dis),
            InfoTarea {
                existe: true,
                activa: false,
                proxima: Some("01/04/2027 09:00:00".into()),
            }
        );
    }
}
