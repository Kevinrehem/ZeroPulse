//! UI panel for Windows Service installation/removal and Unattended Access configuration.

use eframe::egui;

pub enum ServicePanelAction {
    None,
    InstallService,
    UninstallService,
    SaveUnattendedPassword(String),
    ToggleUnattended(bool),
}

pub fn render_service_panel(
    ui: &mut egui::Ui,
    unattended_enabled: &mut bool,
    password_input: &mut String,
) -> ServicePanelAction {
    let mut action = ServicePanelAction::None;

    ui.group(|ui| {
        ui.heading("Windows Service & Unattended Access");
        ui.horizontal(|ui| {
            if ui.button("Install Windows Service (UAC)").clicked() {
                action = ServicePanelAction::InstallService;
            }
            if ui.button("Uninstall Service").clicked() {
                action = ServicePanelAction::UninstallService;
            }
        });

        ui.add_space(6.0);
        if ui
            .checkbox(unattended_enabled, "Enable Unattended Access (Lock/Logon Screen)")
            .changed()
        {
            action = ServicePanelAction::ToggleUnattended(*unattended_enabled);
        }

        ui.horizontal(|ui| {
            ui.label("Unattended Password:");
            ui.add(egui::TextEdit::singleline(password_input).password(true));
            if ui.button("Save (Argon2id + DPAPI)").clicked() && !password_input.is_empty() {
                action = ServicePanelAction::SaveUnattendedPassword(password_input.clone());
                password_input.clear();
            }
        });
    });

    action
}
