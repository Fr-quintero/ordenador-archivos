#![windows_subsystem = "windows"]

mod cli;
mod core;
mod sys;
mod ui;

use clap::Parser;

fn cargar_icono() -> Option<eframe::egui::IconData> {
    let bytes = include_bytes!("../assets/ordenar.ico");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(eframe::egui::IconData {
        rgba: rgba.into_raw(),
        width: w,
        height: h,
    })
}

#[cfg(windows)]
fn adjuntar_consola_si_cli() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    if std::env::args_os().len() > 1 {
        #[cfg(windows)]
        adjuntar_consola_si_cli();

        let args = cli::CliArgs::parse();
        if args.target.is_some()
            || args.root.is_some()
            || args.sin_drive
            || args.bitacora.is_some()
            || args.config.is_some()
        {
            let code = cli::ejecutar_cli(args);
            std::process::exit(code);
        }
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1020.0, 680.0])
        .with_min_inner_size([780.0, 520.0]);
    if let Some(icon) = cargar_icono() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let _ = eframe::run_native(
        "Ordenador de Archivos",
        options,
        Box::new(|cc| Ok(Box::new(ui::OrdenadorApp::new(cc)))),
    );
}
