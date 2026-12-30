use crate::core::config::{cargar_config_estricto, cargar_config_o_default};
use crate::core::descargas::{
    ejecutar_descargas, vigilar_descargas, ModoDescargas, OpcionesDescargas, OpcionesVigilancia,
};
use crate::core::documentos::{ejecutar_documentos, ModoDocumentos, OpcionesDocumentos};
use crate::sys;
use crate::ui::estado_json_default;
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TargetCli {
    Descargas,
    Documentos,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ModoCli {
    Ordenar,
    Simular,
    Raiz,
    Auto,
    Revertir,
    Vigilar,
}

#[derive(Debug, Parser)]
#[command(name = "ordenador-archivos", about = "Ordenador de Descargas y Documentos")]
pub struct CliArgs {
    #[arg(long, value_enum)]
    pub target: Option<TargetCli>,

    #[arg(long, value_enum, default_value_t = ModoCli::Ordenar)]
    pub modo: ModoCli,

    #[arg(long)]
    pub root: Option<PathBuf>,

    #[arg(long)]
    pub sin_drive: bool,

    #[arg(long)]
    pub bitacora: Option<PathBuf>,

    #[arg(long)]
    pub config: Option<PathBuf>,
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
        None => cargar_config_o_default(None),
    };

    match target {
        TargetCli::Descargas => {
            let root = args.root.unwrap_or_else(sys::carpeta_descargas);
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
            let es_auto = matches!(args.modo, ModoCli::Auto);
            let modo = match args.modo {
                ModoCli::Simular => ModoDescargas::Simular,
                ModoCli::Raiz => ModoDescargas::SoloRaiz,
                ModoCli::Revertir => ModoDescargas::Revertir,
                ModoCli::Ordenar | ModoCli::Auto | ModoCli::Vigilar => ModoDescargas::Ordenar,
            };
            let res = ejecutar_descargas(
                &OpcionesDescargas {
                    root,
                    modo,
                    sin_drive: args.sin_drive,
                    origen_corrida: if es_auto { "automático".into() } else { "manual".into() },
                    estado_path: Some(estado_json_default()),
                    bitacora_a_revertir: args.bitacora,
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
            if res.errores > 0 { 1 } else { 0 }
        }
        TargetCli::Documentos => {
            let root = args.root.unwrap_or_else(sys::carpeta_documentos);
            let modo = match args.modo {
                ModoCli::Simular => ModoDocumentos::Simular,
                ModoCli::Revertir => ModoDocumentos::Revertir,
                _ => ModoDocumentos::Ordenar,
            };
            let res = ejecutar_documentos(
                &OpcionesDocumentos {
                    root,
                    modo,
                    sin_drive: args.sin_drive,
                    bitacora_a_revertir: args.bitacora,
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
            if res.errores > 0 { 1 } else { 0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_sin_target_devuelve_error() {
        let code = ejecutar_cli(CliArgs {
            target: None,
            modo: ModoCli::Ordenar,
            root: None,
            sin_drive: true,
            bitacora: None,
            config: None,
        });
        assert_eq!(code, 2);
    }
}
