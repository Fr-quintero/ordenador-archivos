mod clasificador;
mod context;
mod mantenimiento;
mod watcher;

use crate::core::bitacora::{ruta_bitacora_unica, EscritorBitacora};
use crate::core::common::{
    canonicalizar_raiz, confinar_en_raiz, guardar_estado_json, mutex_name_for_root, EstadoJson,
    ResumenEjecucion,
};
use crate::core::config::{validar_config_descargas, ConfigDescargas};
use crate::core::drive::DriveGuard;
use crate::core::reversion::{ejecutar_reversion_desde_bitacora, ParamsReversion};
use crate::sys;
use chrono::Local;
use clasificador::{
    clasificar_carpetas_raiz, clasificar_raiz, limpiar_basura_y_vacios,
    ordenar_interior_documentos, reubicar_en_documentos,
};
use context::Contexto;
use mantenimiento::{buscar_duplicados_md5, podar_carpetas_vacias, renombrar_genericos};
use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub use context::{obtener_estado_descargas, EstadoDescargas};
pub use watcher::{detener_vigilancia, vigilancia_activa, vigilar_descargas, OpcionesVigilancia};

pub const CAT_DOC: &str = "01_Documentos";
pub const CAT_SOFT: &str = "02_Instaladores_Software";
pub const CAT_ZIP: &str = "03_Comprimidos";
pub const CAT_MEDIA: &str = "04_Multimedia";
pub const CAT_CODE: &str = "05_Codigo_Proyectos";

pub const CATS: &[&str] = &[CAT_DOC, CAT_SOFT, CAT_ZIP, CAT_MEDIA, CAT_CODE];
pub const REP_DIR: &str = "_Reporte_Reorganizacion";
pub const DUP_DIR: &str = "_Duplicados_exactos";
pub const REV_DIR: &str = "_Para_Revisar";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoDescargas {
    Ordenar,
    Simular,
    SoloRaiz,
    Revertir,
}

#[derive(Debug, Clone)]
pub struct OpcionesDescargas {
    pub root: PathBuf,
    pub modo: ModoDescargas,
    pub sin_drive: bool,
    pub origen_corrida: String, // "manual" | "automático" | "vigilancia"
    pub estado_path: Option<PathBuf>,
    pub bitacora_a_revertir: Option<PathBuf>,
    pub confirmar_sin_hash: bool,
    pub config: Option<ConfigDescargas>,
}

pub fn ejecutar_descargas(opts: &OpcionesDescargas, on_log: &dyn Fn(&str)) -> ResumenEjecucion {
    let t0 = Instant::now();
    let root = sys::normalizar_raiz(&opts.root);
    if !sys::ruta_larga(&root).exists() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDescargas::Simular,
            cambios: 0,
            errores: 1,
            segundos: 0,
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some(format!("No existe la carpeta: {}", root.display())),
        };
    }

    let mutex_name = mutex_name_for_root("OrdenarDescargas", &root);
    let mutex = sys::RunMutex::try_acquire(&mutex_name);
    if !mutex.is_acquired() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDescargas::Simular,
            cambios: 0,
            errores: 1,
            segundos: 0,
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some("Ya hay otra limpieza de Descargas corriendo.".into()),
        };
    }

    let cfg = opts.config.clone().unwrap_or_default();
    if let Err(err) = validar_config_descargas(&cfg) {
        on_log(&format!("ERROR: {}", err));
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDescargas::Simular,
            cambios: 0,
            errores: 1,
            segundos: t0.elapsed().as_secs(),
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some(err),
        };
    }

    if opts.modo == ModoDescargas::Revertir {
        return ejecutar_reversion_descargas(&root, opts, t0, on_log);
    }

    let root_canon = match canonicalizar_raiz(&root) {
        Ok(r) => r,
        Err(err) => {
            return ResumenEjecucion {
                simulacion: opts.modo == ModoDescargas::Simular,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(err),
            };
        }
    };

    for fijo in [CATS, &[REP_DIR, DUP_DIR, REV_DIR, ".ordenador"]].concat() {
        let p = root.join(fijo);
        if let Err(err) = confinar_en_raiz(&root_canon, &p, "descargas.carpeta_sistema") {
            on_log(&format!("ERROR: {}", err));
            return ResumenEjecucion {
                simulacion: opts.modo == ModoDescargas::Simular,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(err),
            };
        }
    }

    let simular = opts.modo == ModoDescargas::Simular;
    let solo_raiz = opts.modo == ModoDescargas::SoloRaiz;

    let _drive_guard = match DriveGuard::suspender_si_activo(!simular && !opts.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => {
            return ResumenEjecucion {
                simulacion: simular,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(err),
            };
        }
    };

    let escritor = if simular {
        None
    } else {
        let rep = root.join(REP_DIR);
        let arch = ruta_bitacora_unica(&rep);
        match EscritorBitacora::crear(&arch) {
            Ok(w) => Some(w),
            Err(err) => {
                on_log(&format!("ERROR: {}", err));
                return ResumenEjecucion {
                    simulacion: false,
                    cambios: 0,
                    errores: 1,
                    segundos: t0.elapsed().as_secs(),
                    bitacora: None,
                    movimientos: vec![],
                    conteo: vec![],
                    sin_clasificar: vec![],
                    mensaje_error: Some(err),
                };
            }
        }
    };

    if !simular {
        for c in CATS {
            let p = root.join(c);
            if !sys::ruta_larga(&p).exists() {
                let _ = fs::create_dir_all(sys::ruta_larga(&p));
            }
        }
    }

    let mut ctx = Contexto::new(&root, root_canon, simular, escritor, on_log);

    limpiar_basura_y_vacios(&mut ctx, &cfg);
    clasificar_raiz(&mut ctx, &cfg);
    clasificar_carpetas_raiz(&mut ctx, &cfg);
    reubicar_en_documentos(&mut ctx, &cfg);
    if !solo_raiz {
        ordenar_interior_documentos(&mut ctx, &cfg);
    }
    buscar_duplicados_md5(&mut ctx, &cfg);
    renombrar_genericos(&mut ctx, &cfg);
    podar_carpetas_vacias(&mut ctx, &cfg);

    let registros_escritos = ctx.registros_escritos;
    let error_fatal = ctx.error_fatal.take();
    let bitacora_path = if let Some(w) = ctx.bitacora.take() {
        let p = w.path().to_path_buf();
        drop(w);
        if registros_escritos == 0 && error_fatal.is_none() {
            let _ = fs::remove_file(sys::ruta_larga(&p));
            None
        } else {
            Some(p)
        }
    } else {
        None
    };

    let hechos_keys = [
        "clasificar",
        "clasificar_carpeta",
        "ordenar_documentos",
        "reubicar",
        "renombrar",
        "duplicado_exacto",
        "cuarentena_vacio",
        "cuarentena_basura",
        "eliminar_basura",
        "podar_carpeta_vacia",
    ];
    let cambios: usize = hechos_keys.iter().filter_map(|k| ctx.cuenta.get(*k)).sum();
    let mut errores: usize = ctx
        .cuenta
        .iter()
        .filter(|(k, _)| k.starts_with("ERROR_"))
        .map(|(_, v)| *v)
        .sum();
    if error_fatal.is_some() {
        errores = errores.max(1);
    }

    if !simular && error_fatal.is_none() {
        if let Some(ep) = &opts.estado_path {
            let tipo = match opts.modo {
                ModoDescargas::SoloRaiz => "raiz",
                _ => "ordenar",
            };
            let _ = guardar_estado_json(
                ep,
                &EstadoJson {
                    fecha: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                    tipo: tipo.into(),
                    origen: opts.origen_corrida.clone(),
                    cambios,
                    errores,
                    bitacora: bitacora_path
                        .as_ref()
                        .map(|p| sys::sin_prefijo(p).to_string_lossy().to_string()),
                },
            );
        }
    }

    let mut conteo: Vec<(String, usize)> = ctx.cuenta.into_iter().collect();
    conteo.sort_by_key(|a| Reverse(a.1));

    ResumenEjecucion {
        simulacion: simular,
        cambios,
        errores,
        segundos: t0.elapsed().as_secs(),
        bitacora: bitacora_path,
        movimientos: ctx.movimientos,
        conteo,
        sin_clasificar: vec![],
        mensaje_error: error_fatal,
    }
}

fn ejecutar_reversion_descargas(
    root: &Path,
    opts: &OpcionesDescargas,
    t0: Instant,
    on_log: &dyn Fn(&str),
) -> ResumenEjecucion {
    let rep_dir = root.join(REP_DIR);
    let mut carpetas: Vec<PathBuf> = [DUP_DIR, REV_DIR, ".ordenador"]
        .iter()
        .map(|d| root.join(d))
        .collect();
    carpetas.extend(CATS.iter().map(|c| root.join(c)));

    ejecutar_reversion_desde_bitacora(
        &ParamsReversion {
            root,
            dir_bitacoras: &rep_dir,
            bitacora_a_revertir: opts.bitacora_a_revertir.as_ref(),
            sin_drive: opts.sin_drive,
            confirmar_sin_hash: opts.confirmar_sin_hash,
            acciones_revertibles: &[
                "clasificar",
                "clasificar_carpeta",
                "ordenar_documentos",
                "reubicar",
                "renombrar",
                "duplicado_exacto",
                "cuarentena_vacio",
                "cuarentena_basura",
            ],
            carpetas_a_podar: &carpetas,
            etiqueta: "Descargas",
            msg_sin_bitacora: "No hay ninguna bitácora de Descargas pendiente por revertir.",
        },
        t0,
        on_log,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_descargas_simular_y_ordenar() {
        let root = std::env::temp_dir().join(format!("ord_test_desc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("factura.pdf"), b"pdf contenido").unwrap();
        fs::write(root.join("instalador.exe"), b"exe").unwrap();
        fs::write(root.join("vacio.txt"), b"").unwrap();
        fs::write(root.join("descarga.xlsx"), b"xlsx").unwrap();
        fs::write(root.join("en_curso.crdownload"), b"tmp").unwrap();

        let sim = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Simular,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(sim.mensaje_error.is_none());
        assert!(sim.cambios > 0);
        assert!(root.join("factura.pdf").exists());

        let real = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(real.mensaje_error.is_none());
        assert_eq!(real.errores, 0);
        assert!(root.join(CAT_DOC).join("PDF").join("factura.pdf").exists());
        assert!(root.join(CAT_SOFT).join("instalador.exe").exists());
        assert!(root
            .join(REV_DIR)
            .join("vacios_0B")
            .join("vacio.txt")
            .exists());
        assert!(root.join("en_curso.crdownload").exists());
        assert!(real.bitacora.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_duplicados_y_solo_raiz() {
        let root = std::env::temp_dir().join(format!("ord_test_dup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("reporte.pdf"), b"mismo contenido").unwrap();
        fs::write(root.join("reporte (1).pdf"), b"mismo contenido").unwrap();
        fs::write(root.join("nota.txt"), b"texto").unwrap();

        let res = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::SoloRaiz,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(res.errores, 0);
        assert!(root.join(CAT_DOC).join("nota.txt").exists());
        assert!(!root.join(CAT_DOC).join("TXT").join("nota.txt").exists());
        assert!(root.join(CAT_DOC).join("reporte.pdf").exists());
        assert!(root
            .join(DUP_DIR)
            .join(CAT_DOC)
            .join("reporte (1).pdf")
            .exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_simulacion_detecta_colisiones() {
        let root = std::env::temp_dir().join(format!("ord_test_simcol_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(CAT_DOC)).unwrap();
        fs::write(root.join("disco.iso"), b"uno").unwrap();
        fs::write(root.join(CAT_DOC).join("disco.iso"), b"dos").unwrap();

        let sim = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Simular,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(sim.errores, 0);
        let destinos: Vec<&str> = sim.movimientos.iter().map(|m| m.destino.as_str()).collect();
        assert!(destinos
            .iter()
            .any(|d| d.ends_with(r"Imagenes_ISO\disco.iso")));
        assert!(destinos
            .iter()
            .any(|d| d.ends_with(r"Imagenes_ISO\disco_v2.iso")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_ordenar_y_revertir() {
        let root = std::env::temp_dir().join(format!("ord_test_descrev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("contrato.pdf"), b"pdf").unwrap();
        fs::write(root.join("app.exe"), b"exe").unwrap();

        let ord = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.errores, 0);
        assert!(root.join(CAT_DOC).join("PDF").join("contrato.pdf").exists());
        assert!(root.join(CAT_SOFT).join("app.exe").exists());

        let rev = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.errores, 0);
        assert!(root.join("contrato.pdf").exists());
        assert!(root.join("app.exe").exists());
        assert!(!root.join(CAT_DOC).exists());
        assert!(!root.join(CAT_SOFT).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_vigilar_descargas_automatico() {
        let root = std::env::temp_dir().join(format!("ord_test_watch_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let root_w = root.clone();
        let handle = std::thread::spawn(move || {
            vigilar_descargas(
                &OpcionesVigilancia {
                    root: root_w,
                    sin_drive: true,
                    estado_path: None,
                    config: None,
                    notificar: false,
                    debounce_seg_override: Some(1),
                },
                &|_| {},
            )
        });

        for _ in 0..30 {
            if vigilancia_activa(&root) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(vigilancia_activa(&root));

        fs::write(root.join("nueva_descarga.pdf"), b"pdf nuevo").unwrap();

        let esperado = root.join(CAT_DOC).join("PDF").join("nueva_descarga.pdf");
        let mut movido = false;
        for _ in 0..60 {
            if esperado.exists() {
                movido = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        assert!(detener_vigilancia(&root));
        let res = handle.join().unwrap();
        assert!(res.is_ok());
        assert!(movido);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_bitacora_no_escribible_detiene_antes_de_mover() {
        let root = std::env::temp_dir().join(format!("ord_test_bit_err_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("importante.pdf"), b"pdf").unwrap();
        // Bloquear creación de bitácora poniendo un archivo donde debería ir REP_DIR
        fs::write(root.join(REP_DIR), b"bloqueo").unwrap();

        let res = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(res.mensaje_error.is_some());
        assert_eq!(res.cambios, 0);
        assert!(root.join("importante.pdf").exists());
        assert!(!root.join(CAT_DOC).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_cuarentena_basura_anclada_y_fecha_futura() {
        use std::time::{Duration, SystemTime};

        let root = std::env::temp_dir().join(format!("ord_test_basura_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Sub")).unwrap();

        // Falsos positivos que deben sobrevivir intactos
        fs::write(root.join("Sub").join("miThumbs.db"), b"keep1").unwrap();
        fs::write(root.join("Sub").join("x.DS_Store"), b"keep2").unwrap();

        // Thumbs.db viejo (hace 2 horas) y de solo lectura -> debe ir a cuarentena y poderse revertir
        let thumbs = root.join("Sub").join("Thumbs.db");
        {
            let f = fs::File::create(&thumbs).unwrap();
            use std::io::Write;
            (&f).write_all(b"old_thumb").unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(7200))
                .unwrap();
        }
        let mut perms = fs::metadata(&thumbs).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&thumbs, perms).unwrap();

        // .DS_Store con fecha futura -> NO debe tocarse
        let futuro = root.join("Sub").join(".DS_Store");
        {
            let f = fs::File::create(&futuro).unwrap();
            use std::io::Write;
            (&f).write_all(b"future_ds").unwrap();
            f.set_modified(SystemTime::now() + Duration::from_secs(7200))
                .unwrap();
        }

        let res = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(res.mensaje_error.is_none());
        assert_eq!(res.errores, 0);
        // miThumbs.db y x.DS_Store movidos junto con carpeta Sub a 01_Documentos, pero jamás borrados/cuarentenados
        assert!(root.join(CAT_DOC).join("Sub").join("miThumbs.db").exists());
        assert!(root.join(CAT_DOC).join("Sub").join("x.DS_Store").exists());
        // Fecha futura no se movió a cuarentena
        assert!(root.join(CAT_DOC).join("Sub").join(".DS_Store").exists());
        // Thumbs.db viejo salió de Sub y está en .ordenador/cuarentena/<fecha>/Thumbs.db
        assert!(!root.join(CAT_DOC).join("Sub").join("Thumbs.db").exists());
        let fecha_hoy = Local::now().format("%Y-%m-%d").to_string();
        assert!(root
            .join(".ordenador")
            .join("cuarentena")
            .join(&fecha_hoy)
            .join("Thumbs.db")
            .exists());

        // Revertir restaura incluso el Thumbs.db desde cuarentena
        let rev = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.errores, 0);
        assert!(root.join("Sub").join("Thumbs.db").exists());
        assert!(!root.join(".ordenador").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_reversion_rechaza_csv_manipulado_y_archivo_sustituido() {
        let root = std::env::temp_dir().join(format!("ord_test_rev_sec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("doc1.pdf"), b"contenido_original").unwrap();
        let ord = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.errores, 0);

        // 1. Sustituir archivo movido en su destino -> reversión NO debe mover el sustituto
        let dst = root.join(CAT_DOC).join("PDF").join("doc1.pdf");
        fs::write(&dst, b"contenido_sustituto_diferente").unwrap();
        let rev_sub = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: ord.bitacora.clone(),
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev_sub.cambios, 0);
        assert!(rev_sub.errores >= 1);
        assert!(!root.join("doc1.pdf").exists());
        assert!(dst.exists());

        // 2. CSV manipulado con ruta fuera de la raíz -> rechazado
        let bad_csv = root.join(REP_DIR).join("bitacora_manipulada.csv");
        fs::write(
            &bad_csv,
            "fecha;accion;origen;destino;nota;tamano;hash_md5\n2026-12-30T12:00:00;clasificar;..\\..\\afuera.txt;01_Documentos\\PDF\\doc1.pdf;;;\n",
        )
        .unwrap();
        let rev_bad = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: Some(bad_csv),
                confirmar_sin_hash: true,
                config: None,
            },
            &|_| {},
        );
        assert!(rev_bad.mensaje_error.is_some());
        assert_eq!(rev_bad.cambios, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_carpeta_con_basura_podada_revierte_y_no_renombra_crdownload() {
        use std::time::{Duration, SystemTime};

        let root = std::env::temp_dir().join(format!("ord_test_poda_rev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("SubBasura")).unwrap();

        fs::write(root.join("descarga.crdownload"), b"en_curso").unwrap();
        let thumbs = root.join("SubBasura").join("Thumbs.db");
        {
            let f = fs::File::create(&thumbs).unwrap();
            use std::io::Write;
            (&f).write_all(b"old_junk").unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(7200))
                .unwrap();
        }

        let ord = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.errores, 0);
        assert!(root.join("descarga.crdownload").exists());

        let rev = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: ord.bitacora.clone(),
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.errores, 0);
        assert!(root.join("SubBasura").join("Thumbs.db").exists());
        assert!(root.join("descarga.crdownload").exists());
        let bit_name = rev
            .bitacora
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap();
        assert!(bit_name.ends_with("_REVERTIDA.csv"));

        let _ = fs::remove_dir_all(&root);
    }
}
