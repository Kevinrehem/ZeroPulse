//! Home screen UI: Device ID, ad-hoc code, peer connection, and server config.

use eframe::egui;

use crate::session::AppConfig;

pub enum HomeAction {
    None,
    ConnectToPeer,
    RegenerateCode,
    SimulateIncomingRequest,
    SaveAndReconnect,
}

pub fn render_home(
    ui: &mut egui::Ui,
    device_id_hex: &str,
    adhoc_code: &str,
    remote_peer_id: &mut String,
    remote_code: &mut String,
    config: &mut AppConfig,
    status_msg: &str,
) -> HomeAction {
    let mut action = HomeAction::None;

    ui.heading("ZeroPulse — Acesso Remoto Portátil");
    ui.add_space(8.0);

    ui.group(|ui| {
        ui.label("Este Dispositivo (Host Ad-Hoc)");
        ui.horizontal(|ui| {
            ui.label("ID do Dispositivo:");
            ui.monospace(device_id_hex);
            if ui.button("Copiar").clicked() {
                ui.ctx().copy_text(device_id_hex.to_owned());
            }
        });
        ui.horizontal(|ui| {
            ui.label("Código Temporário:");
            ui.monospace(adhoc_code);
            if ui.button("Novo Código").clicked() {
                action = HomeAction::RegenerateCode;
            }
        });
    });

    ui.add_space(10.0);

    ui.group(|ui| {
        ui.label("Conectar a um Dispositivo Remoto (Cliente)");
        ui.horizontal(|ui| {
            ui.label("ID Remoto:");
            ui.text_edit_singleline(remote_peer_id);
        });
        ui.horizontal(|ui| {
            ui.label("Código Ad-Hoc:");
            ui.text_edit_singleline(remote_code);
        });
        ui.horizontal(|ui| {
            if ui.button("Conectar").clicked() {
                action = HomeAction::ConnectToPeer;
            }
            if ui.button("Simular Pedido de Acesso").clicked() {
                action = HomeAction::SimulateIncomingRequest;
            }
        });
    });

    ui.add_space(10.0);

    egui::CollapsingHeader::new("Servidor de Sinalização & Relay")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("URL de Sinalização:");
                ui.text_edit_singleline(&mut config.signaling_url);
            });
            ui.horizontal(|ui| {
                ui.label("Endereço Relay:");
                ui.text_edit_singleline(&mut config.relay_addr);
            });
            if ui.button("Salvar e Reconectar").clicked() {
                action = HomeAction::SaveAndReconnect;
            }
        });

    if !status_msg.is_empty() {
        ui.add_space(8.0);
        ui.colored_label(egui::Color32::LIGHT_BLUE, status_msg);
    }

    action
}
