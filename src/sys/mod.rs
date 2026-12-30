pub mod paths;
pub mod sync;
pub mod win_tasks;

pub use paths::{
    abrir_en_explorador, carpeta_descargas, carpeta_documentos, carpeta_windows,
    es_reparse_point, esta_en_uso, normalizar_raiz, quitar_solo_lectura, reemplazar_atomico,
    rename_sin_sobrescribir, ruta_larga, sin_prefijo,
};
pub use sync::{mutex_esta_activo, DirWatcher, RunMutex, StopEvent, WatchWait};
pub use win_tasks::{
    alternar_tarea_programada, consultar_tarea_programada, crear_acceso_directo_escritorio,
    deshabilitar_tarea, lanzar_vigilante_background, notificar_windows, registrar_tarea_vigilancia,
    run_powershell_hidden, InfoTarea,
};
