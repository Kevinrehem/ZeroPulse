//! Home screen UI: Device ID, ad-hoc code, peer connection, and server config.

use eframe::egui;

use super::theme::{badge, card_frame, primary_button, ACCENT_BLUE, ACCENT_GREEN, TEXT_MUTED};
use crate::session::{auto_format_peer_id_input, AppConfig};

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

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(egui::RichText::new("ZeroPulse").size(24.0).strong());
            ui.label(
                egui::RichText::new("Acesso Remoto P2P Criptografado (E2EE)")
                    .color(TEXT_MUTED)
                    .small(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            badge(ui, "E2EE ChaCha20", ACCENT_GREEN);
        });
    });

    ui.add_space(10.0);

    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(145.0);
            ui.label(egui::RichText::new("Este Dispositivo (Host)").strong().size(15.0));
            ui.label(
                egui::RichText::new("Compartilhe seu ID e código para receber acesso")
                    .color(TEXT_MUTED)
                    .small(),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("ID:").color(TEXT_MUTED));
                ui.label(
                    egui::RichText::new(device_id_hex)
                        .monospace()
                        .size(16.0)
                        .strong(),
                );
                if ui.button("Copiar").clicked() {
                    ui.ctx().copy_text(device_id_hex.to_owned());
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Código:").color(TEXT_MUTED));
                ui.label(
                    egui::RichText::new(adhoc_code)
                        .monospace()
                        .size(16.0)
                        .color(ACCENT_BLUE)
                        .strong(),
                );
                if ui.button("Novo Código").clicked() {
                    action = HomeAction::RegenerateCode;
                }
            });
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(145.0);
            ui.label(
                egui::RichText::new("Conectar a um Dispositivo")
                    .strong()
                    .size(15.0),
            );
            ui.label(
                egui::RichText::new("Informe o ID e o código temporário do host remoto")
                    .color(TEXT_MUTED)
                    .small(),
            );
            ui.add_space(8.0);

            egui::Grid::new("connect_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("ID Remoto:").color(TEXT_MUTED));
                    let id_resp = ui.add(
                        egui::TextEdit::singleline(remote_peer_id)
                            .hint_text("Ex.: 0 000 000 000")
                            .desired_width(180.0),
                    );
                    if id_resp.changed() {
                        let formatted = auto_format_peer_id_input(remote_peer_id);
                        if formatted != *remote_peer_id {
                            *remote_peer_id = formatted;
                        }
                    }
                    ui.end_row();

                    ui.label(egui::RichText::new("Código:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(remote_code)
                            .hint_text("6 dígitos")
                            .desired_width(180.0),
                    );
                    ui.end_row();
                });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(primary_button("Conectar")).clicked() {
                    action = HomeAction::ConnectToPeer;
                }
                if ui.button("Testar Consentimento").clicked() {
                    action = HomeAction::SimulateIncomingRequest;
                }
            });

            if !config.recent_peer_ids.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Recentes:").color(TEXT_MUTED).small());
                    for recent in &config.recent_peer_ids {
                        if ui
                            .small_button(egui::RichText::new(recent).monospace())
                            .clicked()
                        {
                            *remote_peer_id = recent.clone();
                        }
                    }
                });
            }
        });
    });

    ui.add_space(8.0);

    card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            egui::RichText::new("Servidor de Sinalização & Relay").strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            egui::Grid::new("server_cfg_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("URL de Sinalização:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut config.signaling_url).desired_width(320.0),
                    );
                    ui.end_row();

                    ui.label(egui::RichText::new("Endereço Relay:").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut config.relay_addr).desired_width(320.0),
                    );
                    ui.end_row();
                });
            ui.add_space(6.0);
            if ui.add(primary_button("Salvar e Reconectar")).clicked() {
                action = HomeAction::SaveAndReconnect;
            }
        });
    });

    if !status_msg.is_empty() {
        ui.add_space(8.0);
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                badge(ui, "Status", ACCENT_BLUE);
                ui.label(status_msg);
            });
        });
    }

    action
}
