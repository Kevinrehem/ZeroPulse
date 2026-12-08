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

    ui.heading("ZeroPulse Portable Remote Desktop");
    ui.add_space(8.0);

    ui.group(|ui| {
        ui.label("This Device (Ad-Hoc Host)");
        ui.horizontal(|ui| {
            ui.label("Device ID:");
            ui.monospace(device_id_hex);
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(device_id_hex.to_owned());
            }
        });
        ui.horizontal(|ui| {
            ui.label("Temporary Code:");
            ui.monospace(adhoc_code);
            if ui.button("New Code").clicked() {
                action = HomeAction::RegenerateCode;
            }
        });
    });

    ui.add_space(10.0);

    ui.group(|ui| {
        ui.label("Connect to Remote Peer (Client)");
        ui.horizontal(|ui| {
            ui.label("Peer ID:");
            ui.text_edit_singleline(remote_peer_id);
        });
        ui.horizontal(|ui| {
            ui.label("Ad-Hoc Code:");
            ui.text_edit_singleline(remote_code);
        });
        ui.horizontal(|ui| {
            if ui.button("Connect").clicked() {
                action = HomeAction::ConnectToPeer;
            }
            if ui.button("Preview Host Consent Modal").clicked() {
                action = HomeAction::SimulateIncomingRequest;
            }
        });
    });

    ui.add_space(10.0);

    egui::CollapsingHeader::new("Signaling & Relay Server")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Signaling URL:");
                ui.text_edit_singleline(&mut config.signaling_url);
            });
            ui.horizontal(|ui| {
                ui.label("Relay Address:");
                ui.text_edit_singleline(&mut config.relay_addr);
            });
            if ui.button("Save & Reconnect").clicked() {
                action = HomeAction::SaveAndReconnect;
            }
        });

    if !status_msg.is_empty() {
        ui.add_space(8.0);
        ui.colored_label(egui::Color32::LIGHT_BLUE, status_msg);
    }

    action
}
