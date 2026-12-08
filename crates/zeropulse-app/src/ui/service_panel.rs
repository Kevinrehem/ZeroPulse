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
        ui.heading("Serviço do Windows & Acesso Não Assistido");
        ui.horizontal(|ui| {
            if ui.button("Instalar Serviço Windows (UAC)").clicked() {
                action = ServicePanelAction::InstallService;
            }
            if ui.button("Desinstalar Serviço").clicked() {
                action = ServicePanelAction::UninstallService;
            }
        });

        ui.add_space(6.0);
        if ui
            .checkbox(unattended_enabled, "Ativar Acesso Não Assistido (Tela de Bloqueio/Logon)")
            .changed()
        {
            action = ServicePanelAction::ToggleUnattended(*unattended_enabled);
        }

        ui.horizontal(|ui| {
            ui.label("Senha Não Assistida:");
            ui.add(egui::TextEdit::singleline(password_input).password(true));
            if ui.button("Salvar (Argon2id + DPAPI)").clicked() && !password_input.is_empty() {
                action = ServicePanelAction::SaveUnattendedPassword(password_input.clone());
                password_input.clear();
            }
        });
    });

    action
}
