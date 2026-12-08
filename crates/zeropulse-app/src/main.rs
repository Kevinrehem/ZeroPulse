//! Entrypoint for the single-binary portable `zeropulse.exe` desktop application
//! and integrated Windows Service (`--service`, `--install-service`, `--uninstall-service`).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use zeropulse_app::service::{
    install_service, run_service_dispatcher, uninstall_service,
};
use zeropulse_app::ui::ZeroPulseApp;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--service") {
        if let Err(err) = run_service_dispatcher() {
            eprintln!("Service dispatcher error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--install-service") {
        let exe = std::env::current_exe().expect("resolve current exe path");
        if let Err(err) = install_service(&exe) {
            eprintln!("Install service error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--uninstall-service") {
        if let Err(err) = uninstall_service() {
            eprintln!("Uninstall service error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([980.0, 740.0])
        .with_title("ZeroPulse — Acesso Remoto Portátil");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "ZeroPulse",
        options,
        Box::new(|cc| Ok(Box::new(ZeroPulseApp::new(cc)))),
    )
}
