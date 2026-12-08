//! Host granular consent modal for ad-hoc session requests.

use eframe::egui;

use super::theme::{danger_button, primary_button, TEXT_MUTED};
use crate::session::ConsentSelection;

pub enum ConsentAction {
    Pending,
    Accepted(ConsentSelection),
    Rejected,
}

pub fn render_consent_modal(
    ctx: &egui::Context,
    requester_id: &str,
    selection: &mut ConsentSelection,
) -> ConsentAction {
    let mut action = ConsentAction::Pending;

    egui::Window::new("Solicitação de Acesso Remoto")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(340.0);
            ui.label(
                egui::RichText::new(format!(
                    "O dispositivo '{requester_id}' está solicitando acesso a esta máquina."
                ))
                .strong(),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Conceder permissões iniciais (ajustáveis durante a sessão):")
                    .color(TEXT_MUTED)
                    .small(),
            );
            ui.add_space(4.0);
            ui.checkbox(&mut selection.view_screen, "Visualizar Tela");
            ui.checkbox(&mut selection.control_input, "Controlar Mouse e Teclado");
            ui.checkbox(&mut selection.clipboard, "Sincronizar Área de Transferência");
            ui.checkbox(&mut selection.file_transfer, "Transferência de Arquivos");
            ui.checkbox(&mut selection.audio, "Transmissão de Áudio");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.add(primary_button("Aceitar")).clicked() {
                    action = ConsentAction::Accepted(*selection);
                }
                if ui.add(danger_button("Recusar")).clicked() {
                    action = ConsentAction::Rejected;
                }
            });
        });

    action
}
