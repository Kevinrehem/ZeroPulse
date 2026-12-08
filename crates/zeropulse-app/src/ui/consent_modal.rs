//! Host granular consent modal for ad-hoc session requests.

use eframe::egui;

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
            ui.label(format!("O dispositivo '{requester_id}' está solicitando acesso a esta máquina."));
            ui.add_space(6.0);
            ui.label("Conceder permissões:");
            ui.checkbox(&mut selection.view_screen, "Visualizar Tela");
            ui.checkbox(&mut selection.control_input, "Controlar Mouse e Teclado");
            ui.checkbox(&mut selection.clipboard, "Sincronizar Área de Transferência");
            ui.checkbox(&mut selection.file_transfer, "Transferência de Arquivos");
            ui.checkbox(&mut selection.audio, "Transmissão de Áudio");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Aceitar").clicked() {
                    action = ConsentAction::Accepted(*selection);
                }
                if ui.button("Recusar").clicked() {
                    action = ConsentAction::Rejected;
                }
            });
        });

    action
}
