//! UI panel for Windows Service installation/removal and Unattended Access configuration.

use eframe::egui;

use super::theme::{card_frame, primary_button, TEXT_MUTED};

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

    card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            egui::RichText::new("Serviço do Windows & Acesso Não Assistido").strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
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
                .checkbox(
                    unattended_enabled,
                    "Ativar Acesso Não Assistido (Tela de Bloqueio/Logon)",
                )
                .changed()
            {
                action = ServicePanelAction::ToggleUnattended(*unattended_enabled);
            }

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Senha:").color(TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(password_input)
                        .password(true)
                        .desired_width(180.0),
                );
                if ui.add(primary_button("Salvar (Argon2id + DPAPI)")).clicked()
                    && !password_input.is_empty()
                {
                    action = ServicePanelAction::SaveUnattendedPassword(password_input.clone());
                    password_input.clear();
                }
            });
        });
    });

    action
}
