use crate::core::config::{cargar_config_estricto, cargar_config_si_existe};
use crate::core::descargas::{
    ejecutar_descargas, vigilar_descargas, ModoDescargas, OpcionesDescargas, OpcionesVigilancia,
};
use crate::core::documentos::{ejecutar_documentos, ModoDocumentos, OpcionesDocumentos};
use crate::sys;
use crate::ui::estado_json_default;
use clap::{Parser, ValueEnum};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TargetCli {
    Descargas,
    Documentos,
}

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
pub enum ModoCli {
    Simular,
    Ordenar,
    Raiz,
    Auto,
    Revertir,
    Vigilar,
}

impl ModoCli {
    fn as_str(self) -> &'static str {
        match self {
            ModoCli::Simular => "simular",
            ModoCli::Ordenar => "ordenar",
            ModoCli::Raiz => "raiz",
            ModoCli::Auto => "auto",
            ModoCli::Revertir => "revertir",
            ModoCli::Vigilar => "vigilar",
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "ordenador-archivos",
    about = "Ordenador de Descargas y Documentos"
)]
pub struct CliArgs {
    #[arg(long, value_enum)]
    pub target: Option<TargetCli>,

    #[arg(long, value_enum, default_value_t = ModoCli::Simular)]
    pub modo: ModoCli,

    #[arg(long)]
    pub root: Option<PathBuf>,

    #[arg(long)]
    pub sin_drive: bool,

    #[arg(long)]
    pub si: bool,

    #[arg(long)]
    pub notificar: bool,

    #[arg(long)]
    pub bitacora: Option<PathBuf>,

    #[arg(long)]
    pub config: Option<PathBuf>,
}

fn confirmar_operacion(objetivo: &str, modo: ModoCli, root: &Path, auto_si: bool) -> bool {
    if auto_si || modo == ModoCli::Simular {
        return true;
    }
    print!(
        "Vas a ejecutar '{}' en {} sobre '{}'. Escribe 'si' para confirmar: ",
        modo.as_str(),
        objetivo,
        root.display()
    );
    let _ = io::stdout().flush();
    let mut entrada = String::new();
    if io::stdin().read_line(&mut entrada).is_err() {
        eprintln!("Operación cancelada (no se pudo leer confirmación; usa --si para modo no interactivo).");
        return false;
    }
    let resp = entrada.trim().to_ascii_lowercase();
    if resp == "si" || resp == "sí" || resp == "s" {
        true
    } else {
        eprintln!("Operación cancelada (usa --si para confirmar sin interacción).");
        false
    }
}

pub fn ejecutar_cli(args: CliArgs) -> i32 {
    let Some(target) = args.target else {
        eprintln!("ERROR: Debes especificar --target descargas o --target documentos.");
        return 2;
    };

    let cfg = match &args.config {
        Some(p) => match cargar_config_estricto(p) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ERROR: {}", e);
                return 2;
            }
        },
        None => match cargar_config_si_existe(None) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ERROR: {}", e);
                return 2;
            }
        },
    };

    match target {
        TargetCli::Descargas => {
            let root = args.root.unwrap_or_else(sys::carpeta_descargas);
            if !confirmar_operacion("descargas", args.modo, &root, args.si) {
                return 1;
            }

            if matches!(args.modo, ModoCli::Vigilar) {
                return match vigilar_descargas(
                    &OpcionesVigilancia {
                        root,
                        sin_drive: args.sin_drive,
                        estado_path: Some(estado_json_default()),
                        config: Some(cfg.descargas),
                        notificar: true,
                        debounce_seg_override: None,
                    },
                    &|msg| println!("{}", msg),
                ) {
                    Ok(()) => 0,
                    Err(err) => {
                        eprintln!("ERROR: {}", err);
                        1
                    }
                };
            }

            let es_auto = matches!(args.modo, ModoCli::Auto) || args.notificar;
            let modo = match args.modo {
                ModoCli::Simular => ModoDescargas::Simular,
                ModoCli::Raiz => ModoDescargas::SoloRaiz,
                ModoCli::Revertir => ModoDescargas::Revertir,
                ModoCli::Ordenar | ModoCli::Auto => ModoDescargas::Ordenar,
                ModoCli::Vigilar => unreachable!(),
            };
            let res = ejecutar_descargas(
                &OpcionesDescargas {
                    root,
                    modo,
                    sin_drive: args.sin_drive,
                    origen_corrida: if es_auto {
                        "automático".into()
                    } else {
                        "manual".into()
                    },
                    estado_path: Some(estado_json_default()),
                    bitacora_a_revertir: args.bitacora,
                    confirmar_sin_hash: args.si,
                    config: Some(cfg.descargas),
                },
                &|msg| println!("{}", msg),
            );

            if let Some(err) = &res.mensaje_error {
                eprintln!("ERROR: {}", err);
                if es_auto {
                    sys::notificar_windows("Ordenar Descargas: algo falló", err);
                }
                return 1;
            }
            println!(
                "Descargas: {} cambios, {} errores ({} s)",
                res.cambios, res.errores, res.segundos
            );
            if es_auto {
                if res.cambios == 0 && res.errores == 0 {
                    sys::notificar_windows(
                        "Descargas en orden",
                        "Revisión automática: no había nada que mover.",
                    );
                } else if res.errores > 0 {
                    sys::notificar_windows(
                        "Descargas ordenadas, con avisos",
                        &format!(
                            "{} cambios y {} errores. Revisa la bitácora en la app.",
                            res.cambios, res.errores
                        ),
                    );
                } else {
                    sys::notificar_windows(
                        "Descargas ordenadas",
                        &format!("{} cambios en {} s.", res.cambios, res.segundos),
                    );
                }
            }
            if res.errores > 0 {
                1
            } else {
                0
            }
        }
        TargetCli::Documentos => {
            let modo = match args.modo {
                ModoCli::Simular => ModoDocumentos::Simular,
                ModoCli::Ordenar => ModoDocumentos::Ordenar,
                ModoCli::Revertir => ModoDocumentos::Revertir,
                ModoCli::Raiz | ModoCli::Auto | ModoCli::Vigilar => {
                    eprintln!(
                        "ERROR: El modo '--modo {}' no está soportado para '--target documentos'. Modos válidos: simular, ordenar, revertir.",
                        args.modo.as_str()
                    );
                    return 2;
                }
            };
            let root = args.root.unwrap_or_else(sys::carpeta_documentos);
            if !confirmar_operacion("documentos", args.modo, &root, args.si) {
                return 1;
            }
            let res = ejecutar_documentos(
                &OpcionesDocumentos {
                    root,
                    modo,
                    sin_drive: args.sin_drive,
                    bitacora_a_revertir: args.bitacora,
                    confirmar_sin_hash: args.si,
                    config: Some(cfg.documentos),
                },
                &|msg| println!("{}", msg),
            );
            if let Some(err) = &res.mensaje_error {
                eprintln!("ERROR: {}", err);
                return 1;
            }
            println!(
                "Documentos: {} cambios, {} errores ({} s)",
                res.cambios, res.errores, res.segundos
            );
            if res.errores > 0 {
                1
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_cli_sin_target_devuelve_error() {
        let code = ejecutar_cli(CliArgs {
            target: None,
            modo: ModoCli::Simular,
            root: None,
            sin_drive: true,
            si: false,
            notificar: false,
            bitacora: None,
            config: None,
        });
        assert_eq!(code, 2);
    }

    #[test]
    fn test_cli_por_defecto_simula_y_no_mueve() {
        let root = std::env::temp_dir().join(format!("ord_test_cli_sim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("doc.pdf"), b"pdf").unwrap();

        let parsed = CliArgs::try_parse_from([
            "ordenador-archivos",
            "--target",
            "descargas",
            "--root",
            root.to_str().unwrap(),
            "--sin-drive",
        ])
        .unwrap();
        assert_eq!(parsed.modo, ModoCli::Simular);
        let code = ejecutar_cli(parsed);
        assert_eq!(code, 0);
        assert!(root.join("doc.pdf").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_cli_documentos_rechaza_modo_vigilar_sin_mover() {
        let root = std::env::temp_dir().join(format!("ord_test_cli_vig_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Cotizacion_test.xlsx"), b"xlsx").unwrap();

        let code = ejecutar_cli(CliArgs {
            target: Some(TargetCli::Documentos),
            modo: ModoCli::Vigilar,
            root: Some(root.clone()),
            sin_drive: true,
            si: true,
            notificar: false,
            bitacora: None,
            config: None,
        });
        assert_ne!(code, 0);
        assert!(root.join("Cotizacion_test.xlsx").exists());
        assert!(!root.join("02 COTIZACIONES").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_cli_modo_invalido_falla_en_parseo() {
        let err = CliArgs::try_parse_from([
            "ordenador-archivos",
            "--target",
            "descargas",
            "--modo",
            "inventado",
        ]);
        assert!(err.is_err());
    }

    #[test]
    fn test_cli_config_corrupta_avisa_y_no_organiza() {
        let root = std::env::temp_dir().join(format!("ord_test_cli_cfg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.pdf"), b"pdf").unwrap();
        let bad_cfg = root.join("bad_config.json");
        fs::write(&bad_cfg, "{no_es_json").unwrap();

        let code = ejecutar_cli(CliArgs {
            target: Some(TargetCli::Descargas),
            modo: ModoCli::Ordenar,
            root: Some(root.clone()),
            sin_drive: true,
            si: true,
            notificar: false,
            bitacora: None,
            config: Some(bad_cfg),
        });
        assert_eq!(code, 2);
        assert!(root.join("a.pdf").exists());
        assert!(!root.join("01_Documentos").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
